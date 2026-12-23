//! Embedded, read-only dashboard and HTTP API.
mod query;
#[cfg(test)]
mod tests;

use std::borrow::Cow;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result};
use chrono::{Local, NaiveDate};
use serde::Serialize;
use serde_json::json;

use self::query::{fallback_monogram_svg, parse_query, url_decode};
use crate::domain::{OverviewHeatRange, TokenRange};
use crate::infra::categories::CategoryConfig;
use crate::service::DashboardService;

pub fn run(listen: String, service: DashboardService) -> Result<()> {
    let listener = TcpListener::bind(&listen).with_context(|| format!("无法监听 {listen}"))?;
    eprintln!(
        "tailctl web dashboard listening on http://{}",
        listener.local_addr()?
    );
    // The listener's accept queue provides backpressure when all workers are busy.
    const WORKERS: usize = 4;
    thread::scope(|scope| {
        let serve = || {
            for stream in listener.incoming().flatten() {
                let _ = handle(stream, &service);
            }
        };
        for _ in 1..WORKERS {
            scope.spawn(serve);
        }
        serve();
    });
    Ok(())
}

fn handle(mut stream: TcpStream, service: &DashboardService) -> Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(15)))?;
    let mut reader = BufReader::new((&stream).take(16384));
    let mut request = String::new();
    reader.read_line(&mut request)?;
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            return Ok(());
        }
        if line == b"\r\n" || line == b"\n" {
            break;
        }
    }
    let mut parts = request.split_ascii_whitespace();
    let method = parts.next().unwrap_or_default();
    let response = match method {
        "GET" | "HEAD" => route(service, parts.next().unwrap_or_default()).unwrap_or_else(|err| {
            Response::error("500 Internal Server Error", &format!("{err:#}"))
        }),
        _ => Response::error("405 Method Not Allowed", "Method Not Allowed"),
    };
    response.send(&mut stream, method == "HEAD")
}

fn token_heat_ramp_values(palette: &crate::noctalia::Palette) -> [u32; 5] {
    let lagoon = matches!(palette.accent, 0x69dfedff | 0x026075ff);
    let target = if lagoon { palette.mint } else { palette.blue };
    [6, 28, 52, 76, 100].map(|percent| {
        let channel = |shift: u32| {
            let left = (palette.card >> shift) & 255;
            let right = (target >> shift) & 255;
            ((left * (100 - percent) + right * percent) / 100) << shift
        };
        channel(24) | channel(16) | channel(8) | (palette.card & 255)
    })
}

fn dashboard_html() -> &'static str {
    use crate::noctalia::{R_CARD, R_PILL, R_ROW, SCHEME_LABELS, SCHEMES, palette};
    static HTML: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
        use std::fmt::Write;
        let mut css =
            format!(":root{{--radius:{R_CARD}px;--row-radius:{R_ROW}px;--pill:{R_PILL}px;}}");
        let mut options = String::new();
        for (id, label) in SCHEMES.into_iter().zip(SCHEME_LABELS) {
            write!(options, r#"<option value="{id}">{label}</option>"#).unwrap();
            for mode in ["dark", "light"] {
                let p = palette(id, mode == "light");
                if id == "default" && mode == "dark" {
                    css.push_str(":root,");
                }
                write!(
                    css,
                    ":root[data-scheme={id}][data-mode={mode}]{{color-scheme:{mode};"
                )
                .unwrap();
                let token_heat = token_heat_ramp_values(&p);
                let mut vars = vec![
                    ("bg", p.bg),
                    ("panel", p.card),
                    ("row", p.card_2),
                    ("rail", p.sidebar),
                    ("hover", p.card_hover),
                    ("line", p.edge_soft),
                    ("edge", p.edge),
                    ("overlay", p.overlay),
                    ("highlight", p.highlight),
                    ("shadow", p.shadow),
                    ("ink", p.text),
                    ("soft", p.muted),
                    ("accent", p.accent),
                    ("selected", p.accent_dim),
                    ("mint", p.mint),
                    ("mint-dim", p.mint_dim),
                    ("blue", p.blue),
                    ("violet", p.violet),
                    ("amber", p.amber),
                    ("rose", p.rec),
                    ("error", p.err),
                    ("heat-0", p.heat[0]),
                    ("heat-1", p.heat[1]),
                    ("heat-2", p.heat[2]),
                    ("heat-3", p.heat[3]),
                    ("heat-4", p.heat[4]),
                ];
                for (index, value) in token_heat.into_iter().enumerate() {
                    vars.push((
                        match index {
                            0 => "token-heat-0",
                            1 => "token-heat-1",
                            2 => "token-heat-2",
                            3 => "token-heat-3",
                            _ => "token-heat-4",
                        },
                        value,
                    ));
                }
                for (name, value) in vars {
                    write!(css, "--{name}:#{value:08x};").unwrap();
                }
                css.push('}');
            }
        }
        include_str!("web/index.html")
            .replace("/*NOCTALIA*/", &css)
            .replace("<!--SCHEMES-->", &options)
    });
    &HTML
}

fn route(service: &DashboardService, target: &str) -> Result<Response> {
    let (path, raw) = target.split_once('?').unwrap_or((target, ""));
    match path {
        "/" | "/index.html" => {
            return Ok(Response::new(
                "text/html; charset=utf-8",
                dashboard_html().as_bytes(),
            ));
        }
        "/favicon.svg" | "/favicon.ico" => {
            return Ok(Response::new(
                "image/svg+xml",
                include_str!("web/favicon.svg").as_bytes(),
            ));
        }
        "/api/health" => {
            return Response::json(&json!({"ok":true,"version":env!("CARGO_PKG_VERSION")}));
        }
        _ => {}
    }
    if let Some(id) = path.strip_prefix("/api/icon/") {
        let app = url_decode(id);
        if app.is_empty() || app.contains('/') || app.contains("..") {
            return Ok(Response::error("400 Bad Request", "invalid app id"));
        }
        return Ok(match service.icons().resolve_icon(&app) {
            Some(icon) => Response::new(icon.content_type, icon.bytes),
            None => Response::new("image/svg+xml", fallback_monogram_svg(&app).into_bytes()),
        });
    }
    let query = parse_query(raw);
    let param = |key: &str| query.get(key).map(String::as_str);
    let date = param("date")
        .and_then(|d| d.parse::<NaiveDate>().ok())
        .unwrap_or_else(|| Local::now().date_naive());
    let refresh = param("refresh") == Some("1");
    match path {
        "/api/overview" => {
            let days = param("days")
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(7)
                .clamp(7, 31);
            // Historical views have no polling cycle to pick up a cold token cache.
            let blocking = refresh || date != Local::now().date_naive();
            Response::json(&service.load_dashboard(date, days, blocking, refresh)?)
        }
        "/api/bar" => Response::json(&service.load_bar_summary(date, false)?),
        "/api/tokens" => Response::json(&service.load_tokens(date, refresh)),
        "/api/tokens/history" => {
            let range = param("range")
                .and_then(TokenRange::parse)
                .unwrap_or_default();
            Response::json(&service.load_token_history(date, range, refresh))
        }
        "/api/overview/heatmap" => {
            let range = param("range")
                .and_then(OverviewHeatRange::parse)
                .unwrap_or_default();
            let goal_seconds = CategoryConfig::load().daily_goal_seconds();
            Response::json(&service.load_overview_heatmap(date, range, goal_seconds, refresh))
        }
        "/api/export.csv" => Ok(Response::new(
            "text/csv",
            service.load_csv(date)?.into_bytes(),
        )),
        "/api/titles" => {
            let Some(app) = param("app").filter(|s| !s.is_empty()) else {
                return Ok(Response::error(
                    "400 Bad Request",
                    "missing app query parameter",
                ));
            };
            let limit = param("limit")
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(40)
                .clamp(1, 200);
            let titles = service.load_titles(date, app, limit)?;
            Response::json(
                &json!({"date":date,"app":app,"meta":service.icons().resolve_meta(app),"titles":titles}),
            )
        }
        "/api/timeline" => {
            #[derive(Serialize)]
            struct Timeline<'a> {
                date: NaiveDate,
                blocks: &'a [crate::domain::TimelineBlock],
                metas: HashMap<&'a str, crate::domain::AppMeta>,
            }
            let blocks = service.load_timeline(date)?;
            let mut metas = HashMap::new();
            for block in &blocks {
                metas
                    .entry(block.app.as_str())
                    .or_insert_with(|| service.icons().resolve_meta(&block.app));
            }
            Response::json(&Timeline {
                date,
                blocks: &blocks,
                metas,
            })
        }
        _ => Ok(Response::error("404 Not Found", "Not Found")),
    }
}

struct Response {
    status: &'static str,
    mime: &'static str,
    body: Cow<'static, [u8]>,
}

#[cfg(test)]
mod history_route_tests {
    use super::*;

    #[test]
    fn history_query_defaults_and_theme_heat_variables_are_present() {
        let query = parse_query("");
        let date = query
            .get("date")
            .and_then(|value| value.parse::<NaiveDate>().ok())
            .unwrap_or_else(|| Local::now().date_naive());
        let range = query
            .get("range")
            .and_then(|value| TokenRange::parse(value))
            .unwrap_or_default();
        let refresh = query.get("refresh") == Some(&"1".to_owned());
        assert_eq!(date, Local::now().date_naive());
        assert_eq!(range, TokenRange::Day);
        assert!(!refresh);
        let html = dashboard_html();
        for level in 0..=4 {
            assert!(html.contains(&format!("--heat-{level}:")));
            assert!(html.contains(&format!("--token-heat-{level}:")));
        }
    }
}
impl Response {
    fn new(mime: &'static str, body: impl Into<Cow<'static, [u8]>>) -> Self {
        Self {
            status: "200 OK",
            mime,
            body: body.into(),
        }
    }

    fn json(value: &impl Serialize) -> Result<Self> {
        Ok(Self::new("application/json", serde_json::to_vec(value)?))
    }

    fn error(status: &'static str, message: &str) -> Self {
        Self {
            status,
            ..Self::new(
                "application/json",
                json!({"error": message}).to_string().into_bytes(),
            )
        }
    }

    fn send(self, out: &mut impl Write, head: bool) -> Result<()> {
        let cache = if self.mime.starts_with("image/") {
            "public, max-age=3600"
        } else {
            "no-store"
        };
        let download = if self.mime == "text/csv" {
            "Content-Disposition: attachment\r\n"
        } else {
            ""
        };
        let header = format!(
            "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: {cache}\r\n{download}Connection: close\r\n\r\n",
            self.status,
            self.mime,
            self.body.len()
        );
        out.write_all(header.as_bytes())?;
        if !head {
            out.write_all(&self.body)?;
        }
        Ok(())
    }
}
