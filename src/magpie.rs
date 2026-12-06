//! Magpie token usage collector (local file or remote host over SSH, e.g. `j1900`).
//!
//! Reads the tail of Magpie's `usage.jsonl` (never transferring the full 100+ MB file)
//! and aggregates daily / hourly / per-model / per-agent / 7-day token statistics,
//! with a short in-memory TTL cache so frequent dashboard refreshes stay instant.

use std::collections::{HashMap, HashSet};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use chrono::NaiveDate;
use serde::Deserialize;

use crate::model::{TokenAgentUsage, TokenDayUsage, TokenModelUsage, TokenSummary};

const CACHE_TTL: Duration = Duration::from_secs(20);
const DEFAULT_HOST: &str = "j1900";
const DEFAULT_PATH: &str = "/home/vitus/.config/magpie/usage.jsonl";

#[derive(Debug, Clone)]
pub struct MagpieConfig {
    pub host: Option<String>,
    pub path: String,
    pub enabled: bool,
}

impl MagpieConfig {
    pub fn from_env_or_default(host_override: Option<String>) -> Self {
        if let Ok(v) = std::env::var("TAILCTL_MAGPIE_DISABLE")
            && (v == "1" || v.eq_ignore_ascii_case("true"))
        {
            return Self {
                host: None,
                path: DEFAULT_PATH.to_owned(),
                enabled: false,
            };
        }
        let host = host_override
            .or_else(|| {
                std::env::var("TAILCTL_MAGPIE_HOST")
                    .ok()
                    .filter(|s| !s.is_empty())
            })
            .or_else(|| Some(DEFAULT_HOST.to_owned()));
        let path = std::env::var("TAILCTL_MAGPIE_PATH")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| DEFAULT_PATH.to_owned());
        Self {
            host,
            path,
            enabled: true,
        }
    }

    pub fn source_label(&self) -> String {
        match &self.host {
            Some(h) if h != "local" && h != "localhost" => format!("magpie@{h}"),
            _ => "magpie@local".to_owned(),
        }
    }
}

struct CachedSummary {
    fetched_at: Instant,
    summary: TokenSummary,
}

#[derive(Default)]
struct CacheState {
    entries: HashMap<String, CachedSummary>,
    in_flight: HashSet<String>,
}

#[derive(Clone)]
pub struct MagpieClient {
    config: MagpieConfig,
    cache: Arc<Mutex<CacheState>>,
}

impl MagpieClient {
    pub fn new(config: MagpieConfig) -> Self {
        Self {
            config,
            cache: Arc::new(Mutex::new(CacheState::default())),
        }
    }

    /// Non-blocking cache lookup for latency-sensitive endpoints like `/api/bar`.
    /// Immediately returns the latest cached summary (even if stale) and kicks off
    /// at most one background refresh thread when TTL has expired.
    pub fn summary_nonblocking(&self, date: NaiveDate) -> TokenSummary {
        let date_str = date.to_string();
        if !self.config.enabled {
            return unavailable_summary(
                &date_str,
                &self.config.source_label(),
                "已禁用 Magpie 采集",
            );
        }

        let (cached, needs_refresh) = {
            let mut state = match self.cache.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            let existing = state
                .entries
                .get(&date_str)
                .map(|e| (e.summary.clone(), e.fetched_at.elapsed() >= CACHE_TTL));
            let stale = existing.as_ref().map(|(_, s)| *s).unwrap_or(true);
            let start_bg = stale && state.in_flight.insert(date_str.clone());
            (existing.map(|(s, _)| s), start_bg)
        };

        if needs_refresh {
            let client = self.clone();
            thread::spawn(move || {
                let fresh = match client.fetch_summary(date) {
                    Ok(s) => s,
                    Err(err) => {
                        unavailable_summary(&date.to_string(), &client.config.source_label(), &err)
                    }
                };
                let key = date.to_string();
                let mut state = match client.cache.lock() {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
                state.in_flight.remove(&key);
                let keep_old = !fresh.available
                    && state.entries.get(&key).is_some_and(|e| e.summary.available);
                if !keep_old {
                    state.entries.insert(
                        key,
                        CachedSummary {
                            fetched_at: Instant::now(),
                            summary: fresh,
                        },
                    );
                }
            });
        }

        cached.unwrap_or_else(|| {
            unavailable_summary(&date_str, &self.config.source_label(), "正在同步 Magpie...")
        })
    }

    pub fn summary(&self, date: NaiveDate, force_refresh: bool) -> TokenSummary {
        let date_str = date.to_string();
        if !self.config.enabled {
            return unavailable_summary(
                &date_str,
                &self.config.source_label(),
                "已禁用 Magpie 采集",
            );
        }

        if !force_refresh
            && let Ok(state) = self.cache.lock()
            && let Some(entry) = state.entries.get(&date_str)
            && entry.fetched_at.elapsed() < CACHE_TTL
        {
            return entry.summary.clone();
        }

        let summary = match self.fetch_summary(date) {
            Ok(s) => s,
            Err(err) => unavailable_summary(&date_str, &self.config.source_label(), &err),
        };

        if let Ok(mut state) = self.cache.lock() {
            state.entries.insert(
                date_str,
                CachedSummary {
                    fetched_at: Instant::now(),
                    summary: summary.clone(),
                },
            );
        }
        summary
    }
    fn fetch_summary(&self, date: NaiveDate) -> Result<TokenSummary, String> {
        let dates: Vec<String> = (0..7)
            .rev()
            .filter_map(|ago| date.checked_sub_days(chrono::Days::new(ago)))
            .map(|d| d.to_string())
            .collect();
        let target_date = date.to_string();
        let script = build_python_aggregator(&self.config.path, &target_date, &dates);

        let output = match self.config.host.as_deref() {
            Some(host) if host != "local" && host != "localhost" => Command::new("ssh")
                .args([
                    "-o",
                    "BatchMode=yes",
                    "-o",
                    "ConnectTimeout=3",
                    "-o",
                    "StrictHostKeyChecking=accept-new",
                    host,
                    "python3",
                    "-",
                ])
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .and_then(|mut child| {
                    use std::io::Write;
                    if let Some(mut stdin) = child.stdin.take() {
                        let _ = stdin.write_all(script.as_bytes());
                    }
                    child.wait_with_output()
                })
                .map_err(|e| format!("无法执行 ssh {host}: {e}"))?,
            _ => Command::new("python3")
                .args(["-c", &script])
                .output()
                .map_err(|e| format!("无法执行 python3: {e}"))?,
        };

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            return Err(if stderr.is_empty() {
                format!("Magpie 查询退出码 {:?}", output.status.code())
            } else {
                stderr
            });
        }

        let raw: RawTokenSummary = serde_json::from_slice(&output.stdout)
            .map_err(|e| format!("解析 Magpie 输出失败: {e}"))?;

        let mut hourly = [0_u64; 24];
        for (idx, val) in raw.hourly_tokens.into_iter().take(24).enumerate() {
            hourly[idx] = val;
        }

        Ok(TokenSummary {
            date: target_date,
            source: self.config.source_label(),
            available: true,
            error: None,
            requests: raw.requests,
            input_tokens: raw.input_tokens,
            output_tokens: raw.output_tokens,
            cache_read_tokens: raw.cache_read_tokens,
            cache_write_tokens: raw.cache_write_tokens,
            total_tokens: raw.total_tokens,
            hourly_tokens: hourly,
            models: raw.models,
            agents: raw.agents,
            recent_days: raw.recent_days,
        })
    }
}

#[derive(Deserialize)]
struct RawTokenSummary {
    requests: u64,
    input_tokens: u64,
    output_tokens: u64,
    cache_read_tokens: u64,
    cache_write_tokens: u64,
    total_tokens: u64,
    hourly_tokens: Vec<u64>,
    models: Vec<TokenModelUsage>,
    agents: Vec<TokenAgentUsage>,
    recent_days: Vec<TokenDayUsage>,
}

fn unavailable_summary(date: &str, source: &str, err: &str) -> TokenSummary {
    TokenSummary {
        date: date.to_owned(),
        source: source.to_owned(),
        available: false,
        error: Some(err.to_owned()),
        requests: 0,
        input_tokens: 0,
        output_tokens: 0,
        cache_read_tokens: 0,
        cache_write_tokens: 0,
        total_tokens: 0,
        hourly_tokens: [0; 24],
        models: Vec::new(),
        agents: Vec::new(),
        recent_days: Vec::new(),
    }
}

/// Generates a compact Python script that reads backward from the tail of `usage.jsonl`
/// in chunks until it passes the oldest requested date (stopping early, usually < 50ms).
fn build_python_aggregator(path: &str, target_date: &str, dates: &[String]) -> String {
    let path_json = serde_json::to_string(path).unwrap_or_else(|_| "\"\"".to_owned());
    let target_json = serde_json::to_string(target_date).unwrap_or_else(|_| "\"\"".to_owned());
    let dates_json = serde_json::to_string(dates).unwrap_or_else(|_| "[]".to_owned());
    format!(
        r#"import json, os, sys
path = {path_json}
target = {target_json}
dates = {dates_json}
date_set = set(dates)
min_date = min(dates) if dates else target

if not os.path.isfile(path):
    sys.stderr.write("usage.jsonl not found: " + path)
    sys.exit(1)

size = os.path.getsize(path)
chunk_size = 8 * 1024 * 1024
pos = size
carry = b""
matched_lines = []

with open(path, "rb") as f:
    while pos > 0:
        step = min(chunk_size, pos)
        pos -= step
        f.seek(pos)
        buf = f.read(step) + carry
        lines = buf.split(b"\n")
        carry = lines[0] if pos > 0 else b""
        scan = lines[1:] if pos > 0 else lines
        oldest_in_chunk = None
        for raw in scan:
            if not raw:
                continue
            idx = raw.find(b'"t":"')
            if idx < 0:
                continue
            day = raw[idx+5:idx+15].decode("ascii", "ignore")
            if len(day) == 10 and (oldest_in_chunk is None or day < oldest_in_chunk):
                oldest_in_chunk = day
            if day in date_set:
                matched_lines.append(raw)
        if oldest_in_chunk is not None and oldest_in_chunk < min_date:
            break
    if pos == 0 and carry:
        idx = carry.find(b'"t":"')
        if idx >= 0:
            day = carry[idx+5:idx+15].decode("ascii", "ignore")
            if day in date_set:
                matched_lines.append(carry)

req = tin = tout = cr = cw = 0
hourly = [0] * 24
models = {{}}
agents = {{}}
daily = {{d: [0, 0] for d in dates}}

for raw in matched_lines:
    try:
        ev = json.loads(raw)
    except Exception:
        continue
    ts = ev.get("t") or ""
    if len(ts) < 13:
        continue
    day = ts[:10]
    if day not in date_set:
        continue
    i_tok = int(ev.get("in") or 0)
    o_tok = int(ev.get("out") or 0)
    cr_tok = int(ev.get("cache_read") or 0)
    cw_tok = int(ev.get("cache_write") or 0)
    tot = i_tok + o_tok + cr_tok + cw_tok
    daily[day][0] += 1
    daily[day][1] += tot
    if day != target:
        continue
    req += 1
    tin += i_tok
    tout += o_tok
    cr += cr_tok
    cw += cw_tok
    try:
        hr = int(ts[11:13])
        if 0 <= hr < 24:
            hourly[hr] += tot
    except Exception:
        pass
    m_name = ev.get("model") or ev.get("served") or "unknown"
    p_name = ev.get("provider") or "unknown"
    key = (m_name, p_name)
    m = models.get(key)
    if m is None:
        m = [0, 0, 0, 0, 0, 0]
        models[key] = m
    m[0] += 1; m[1] += i_tok; m[2] += o_tok; m[3] += cr_tok; m[4] += cw_tok; m[5] += tot
    a_name = ev.get("agent") or ev.get("callerKeyName") or "unknown"
    a = agents.get(a_name)
    if a is None:
        a = [0, 0]
        agents[a_name] = a
    a[0] += 1; a[1] += tot

model_list = [
    {{"model": k[0], "provider": k[1], "requests": v[0], "input_tokens": v[1], "output_tokens": v[2],
      "cache_read_tokens": v[3], "cache_write_tokens": v[4], "total_tokens": v[5]}}
    for k, v in sorted(models.items(), key=lambda kv: (-kv[1][5], kv[0][0]))
]
agent_list = [
    {{"agent": k, "requests": v[0], "total_tokens": v[1]}}
    for k, v in sorted(agents.items(), key=lambda kv: (-kv[1][1], kv[0]))
]
recent = [{{"date": d, "requests": daily[d][0], "total_tokens": daily[d][1]}} for d in dates]

print(json.dumps({{
    "requests": req,
    "input_tokens": tin,
    "output_tokens": tout,
    "cache_read_tokens": cr,
    "cache_write_tokens": cw,
    "total_tokens": tin + tout + cr + cw,
    "hourly_tokens": hourly,
    "models": model_list[:20],
    "agents": agent_list[:12],
    "recent_days": recent,
}}))
"#
    )
}
