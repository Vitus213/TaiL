//! Embedded HTTP server for the TaiL desktop web dashboard.
//!
//! Zero extra crate dependencies: uses `std::net::TcpListener` with one short-lived
//! worker thread per connection, serving the embedded SPA (`src/web/index.html`),
//! ActivityWatch / Magpie JSON APIs, and cached XDG application icons.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result};
use chrono::{Local, NaiveDate};
use serde::Serialize;

use crate::api::Client;
use crate::icons::{AppMeta, IconResolver};
use crate::magpie::{MagpieClient, MagpieConfig};
use crate::model::{
    AwHealth, DayUsage, Snapshot, TimelineBlock, TitleUsage, TokenSummary, WebSummary,
};
const INDEX_HTML: &str = include_str!("web/index.html");
const CHARTS_WASM: &[u8] = include_bytes!("web/charts.wasm");
const FAVICON_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0%" stop-color="#2dd4bf"/><stop offset="100%" stop-color="#0d9488"/></linearGradient></defs><rect width="64" height="64" rx="16" fill="#0e1726"/><circle cx="32" cy="32" r="21" fill="none" stroke="url(#g)" stroke-width="5"/><path d="M32 19v13l9 6" fill="none" stroke="#5eead4" stroke-width="5" stroke-linecap="round" stroke-linejoin="round"/></svg>"##;

pub struct ServerConfig {
    pub listen: String,
    pub aw_url: String,
    pub host: String,
    pub magpie: MagpieConfig,
}

struct AppState {
    aw_url: String,
    host: String,
    icons: IconResolver,
    magpie: MagpieClient,
}

#[derive(Serialize)]
struct EnrichedApp {
    app: String,
    display_name: String,
    category: String,
    has_icon: bool,
    seconds: f64,
}

#[derive(Serialize)]
struct CategoryUsage {
    category: String,
    seconds: f64,
    apps: usize,
}

#[derive(Serialize)]
struct OverviewPayload {
    snapshot: Snapshot,
    apps: Vec<EnrichedApp>,
    categories: Vec<CategoryUsage>,
    week: Vec<DayUsage>,
    web: WebSummary,
    tokens: TokenSummary,
    current_meta: Option<AppMeta>,
}

#[derive(Serialize)]
struct TitlesPayload {
    date: String,
    app: String,
    meta: AppMeta,
    titles: Vec<TitleUsage>,
}

#[derive(Serialize)]
struct TimelinePayload {
    date: String,
    blocks: Vec<TimelineBlock>,
    metas: HashMap<String, AppMeta>,
}

#[derive(Serialize)]
struct BarTopApp {
    app: String,
    name: String,
    seconds: f64,
}

#[derive(Serialize)]
struct BarSummaryPayload {
    date: String,
    status: String,
    active_seconds: f64,
    idle_seconds: f64,
    current_app: Option<String>,
    current_name: Option<String>,
    top_app: Option<String>,
    top_app_seconds: f64,
    top_apps: Vec<BarTopApp>,
    tokens_today: u64,
    tokens_available: bool,
    requests_today: u64,
    aw: AwHealth,
}
pub fn run(config: ServerConfig) -> Result<()> {
    let listener =
        TcpListener::bind(&config.listen).with_context(|| format!("无法监听 {}", config.listen))?;
    let addr: SocketAddr = listener.local_addr().context("获取监听地址失败")?;
    eprintln!("tailctl web dashboard listening on http://{addr}");

    let state = Arc::new(AppState {
        aw_url: config.aw_url,
        host: config.host,
        icons: IconResolver::new(),
        magpie: MagpieClient::new(config.magpie),
    });

    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let state = Arc::clone(&state);
        thread::spawn(move || {
            let _ = handle_connection(stream, &state);
        });
    }
    Ok(())
}

fn handle_connection(mut stream: TcpStream, state: &AppState) -> Result<()> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));

    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(());
    }
    // Drain headers
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line)?;
        if n == 0 || line == "\r\n" || line == "\n" {
            break;
        }
    }

    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("/");
    if method != "GET" && method != "HEAD" {
        return write_response(
            &mut stream,
            "405 Method Not Allowed",
            "text/plain; charset=utf-8",
            b"Method Not Allowed",
            None,
        );
    }

    let (raw_path, raw_query) = target.split_once('?').unwrap_or((target, ""));
    let query = parse_query(raw_query);

    match raw_path {
        "/" | "/index.html" => write_response(
            &mut stream,
            "200 OK",
            "text/html; charset=utf-8",
            INDEX_HTML.as_bytes(),
            Some("no-cache"),
        ),
        "/charts.wasm" => write_response(
            &mut stream,
            "200 OK",
            "application/wasm",
            CHARTS_WASM,
            Some("no-cache"),
        ),
        "/favicon.svg" | "/favicon.ico" => write_response(
            &mut stream,
            "200 OK",
            "image/svg+xml",
            FAVICON_SVG.as_bytes(),
            Some("public, max-age=86400"),
        ),
        "/api/health" => write_json(
            &mut stream,
            "200 OK",
            &serde_json::json!({ "ok": true, "version": env!("CARGO_PKG_VERSION") }),
        ),
        "/api/overview" => {
            let date = parse_date_param(query.get("date").map(String::as_str));
            let days = query
                .get("days")
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(7)
                .clamp(7, 31);
            let refresh_tokens = query.get("refresh").map(String::as_str) == Some("1");
            match build_overview(state, date, days, refresh_tokens) {
                Ok(payload) => write_json(&mut stream, "200 OK", &payload),
                Err(err) => write_json(
                    &mut stream,
                    "500 Internal Server Error",
                    &serde_json::json!({ "error": format!("{err:#}") }),
                ),
            }
        }
        "/api/bar" => {
            let date = Local::now().date_naive();
            match build_bar_summary(state, date) {
                Ok(payload) => write_json(&mut stream, "200 OK", &payload),
                Err(err) => write_json(
                    &mut stream,
                    "500 Internal Server Error",
                    &serde_json::json!({ "error": format!("{err:#}") }),
                ),
            }
        }
        "/api/titles" => {
            let date = parse_date_param(query.get("date").map(String::as_str));
            let Some(app) = query.get("app").filter(|a| !a.is_empty()) else {
                return write_json(
                    &mut stream,
                    "400 Bad Request",
                    &serde_json::json!({ "error": "missing app query parameter" }),
                );
            };
            let limit = query
                .get("limit")
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(40)
                .clamp(1, 200);
            match Client::new(&state.aw_url, &state.host).and_then(|c| c.titles(date, app, limit)) {
                Ok(titles) => {
                    let meta = state.icons.resolve_meta(app);
                    write_json(
                        &mut stream,
                        "200 OK",
                        &TitlesPayload {
                            date: date.to_string(),
                            app: app.clone(),
                            meta,
                            titles,
                        },
                    )
                }
                Err(err) => write_json(
                    &mut stream,
                    "500 Internal Server Error",
                    &serde_json::json!({ "error": format!("{err:#}") }),
                ),
            }
        }
        "/api/timeline" => {
            let date = parse_date_param(query.get("date").map(String::as_str));
            match Client::new(&state.aw_url, &state.host).and_then(|c| c.timeline_blocks(date)) {
                Ok(blocks) => {
                    let mut metas = HashMap::new();
                    for b in &blocks {
                        if !metas.contains_key(&b.app) {
                            metas.insert(b.app.clone(), state.icons.resolve_meta(&b.app));
                        }
                    }
                    write_json(
                        &mut stream,
                        "200 OK",
                        &TimelinePayload {
                            date: date.to_string(),
                            blocks,
                            metas,
                        },
                    )
                }
                Err(err) => write_json(
                    &mut stream,
                    "500 Internal Server Error",
                    &serde_json::json!({ "error": format!("{err:#}") }),
                ),
            }
        }
        "/api/tokens" => {
            let date = parse_date_param(query.get("date").map(String::as_str));
            let refresh = query.get("refresh").map(String::as_str) == Some("1");
            let summary = state.magpie.summary(date, refresh);
            write_json(&mut stream, "200 OK", &summary)
        }
        path if path.starts_with("/api/icon/") => {
            let raw_id = &path["/api/icon/".len()..];
            let app_id = url_decode(raw_id);
            if app_id.is_empty() || app_id.contains('/') || app_id.contains("..") {
                return write_response(
                    &mut stream,
                    "400 Bad Request",
                    "text/plain; charset=utf-8",
                    b"invalid app id",
                    None,
                );
            }
            if let Some(icon) = state.icons.resolve_icon(&app_id) {
                write_response(
                    &mut stream,
                    "200 OK",
                    icon.content_type,
                    &icon.bytes,
                    Some("public, max-age=3600"),
                )
            } else {
                let fallback = fallback_monogram_svg(&app_id);
                write_response(
                    &mut stream,
                    "200 OK",
                    "image/svg+xml",
                    fallback.as_bytes(),
                    Some("public, max-age=3600"),
                )
            }
        }
        _ => write_response(
            &mut stream,
            "404 Not Found",
            "text/plain; charset=utf-8",
            b"Not Found",
            None,
        ),
    }
}

fn build_overview(
    state: &AppState,
    date: NaiveDate,
    days: u64,
    refresh_tokens: bool,
) -> Result<OverviewPayload> {
    let client = Client::new(&state.aw_url, &state.host)?;
    let snapshot = client.snapshot(date)?;
    let week = client.recent_days(date, days).unwrap_or_default();
    let web = client.web_summary(date, 40).unwrap_or(WebSummary {
        total_seconds: 0.0,
        audible_seconds: 0.0,
        max_tabs: 0,
        domains: Vec::new(),
        pages: Vec::new(),
        bucket: None,
    });
    let tokens = state.magpie.summary(date, refresh_tokens);

    let mut cat_map: HashMap<String, (f64, usize)> = HashMap::new();
    let apps: Vec<EnrichedApp> = snapshot
        .apps
        .iter()
        .map(|a| {
            let meta = state.icons.resolve_meta(&a.app);
            let entry = cat_map.entry(meta.category.clone()).or_insert((0.0, 0));
            entry.0 += a.seconds;
            entry.1 += 1;
            EnrichedApp {
                app: a.app.clone(),
                display_name: meta.display_name,
                category: meta.category,
                has_icon: meta.has_icon,
                seconds: a.seconds,
            }
        })
        .collect();

    let mut categories: Vec<CategoryUsage> = cat_map
        .into_iter()
        .map(|(category, (seconds, apps))| CategoryUsage {
            category,
            seconds,
            apps,
        })
        .collect();
    categories.sort_unstable_by(|a, b| {
        b.seconds
            .total_cmp(&a.seconds)
            .then_with(|| a.category.cmp(&b.category))
    });

    let current_meta = snapshot
        .current_app
        .as_deref()
        .map(|id| state.icons.resolve_meta(id));

    Ok(OverviewPayload {
        snapshot,
        apps,
        categories,
        week,
        web,
        tokens,
        current_meta,
    })
}

fn build_bar_summary(state: &AppState, date: NaiveDate) -> Result<BarSummaryPayload> {
    let client = Client::new(&state.aw_url, &state.host)?;
    let snapshot = client.snapshot(date)?;
    let aw = client.aw_health();
    // Never block the top bar on SSH to j1900; returns cached tokens immediately & refreshes in bg.
    let tokens = state.magpie.summary_nonblocking(date);
    let current_name = snapshot
        .current_app
        .as_deref()
        .map(|id| state.icons.resolve_meta(id).display_name);
    let top_apps: Vec<BarTopApp> = snapshot
        .apps
        .iter()
        .take(6)
        .map(|a| BarTopApp {
            app: a.app.clone(),
            name: state.icons.resolve_meta(&a.app).display_name,
            seconds: a.seconds,
        })
        .collect();
    let (top_app, top_app_seconds) = top_apps
        .first()
        .map(|a| (Some(a.name.clone()), a.seconds))
        .unwrap_or((None, 0.0));

    Ok(BarSummaryPayload {
        date: snapshot.date,
        status: snapshot.status,
        active_seconds: snapshot.active_seconds,
        idle_seconds: snapshot.idle_seconds,
        current_app: snapshot.current_app,
        current_name,
        top_app,
        top_app_seconds,
        top_apps,
        tokens_today: tokens.total_tokens,
        tokens_available: tokens.available,
        requests_today: tokens.requests,
        aw,
    })
}

fn write_json<T: Serialize>(stream: &mut TcpStream, status: &str, value: &T) -> Result<()> {
    let body = serde_json::to_vec(value)?;
    write_response(
        stream,
        status,
        "application/json; charset=utf-8",
        &body,
        Some("no-store"),
    )
}

fn write_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &[u8],
    cache_control: Option<&str>,
) -> Result<()> {
    let cache_header = match cache_control {
        Some(cc) => format!("Cache-Control: {cc}\r\n"),
        None => String::new(),
    };
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\n{cache_header}Connection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()?;
    Ok(())
}

fn parse_date_param(raw: Option<&str>) -> NaiveDate {
    raw.and_then(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok())
        .unwrap_or_else(|| Local::now().date_naive())
}

fn parse_query(raw: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for pair in raw.split('&').filter(|s| !s.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        map.insert(url_decode(k), url_decode(v));
    }
    map
}

fn url_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                    out.push((hi << 4) | lo);
                    i += 3;
                } else {
                    out.push(bytes[i]);
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn fallback_monogram_svg(app_id: &str) -> String {
    let short = app_id.rsplit('.').next().unwrap_or(app_id);
    let ch = short
        .chars()
        .find(|c| c.is_alphanumeric())
        .unwrap_or('?')
        .to_ascii_uppercase();
    let hash: usize = app_id.bytes().fold(0_usize, |acc, b| {
        acc.wrapping_mul(31).wrapping_add(b as usize)
    });
    let palette = [
        ("#14b8a6", "#042f2e"),
        ("#0ea5e9", "#082f49"),
        ("#8b5cf6", "#2e1065"),
        ("#f59e0b", "#451a03"),
        ("#ec4899", "#500724"),
        ("#10b981", "#022c22"),
    ];
    let (bg, fg) = palette[hash % palette.len()];
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><rect width="64" height="64" rx="16" fill="{bg}"/><text x="32" y="42" text-anchor="middle" font-family="system-ui,sans-serif" font-size="30" font-weight="700" fill="{fg}">{ch}</text></svg>"##
    )
}
