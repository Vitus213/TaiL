//! Magpie token usage collector (local file or remote host over SSH, e.g. `j1900`).
//!
//! Features:
//! - Tail-chunk backward scan on `usage.jsonl` (stops early once past oldest requested date)
//! - Non-blocking in-memory TTL cache + lightweight disk cache (`~/.cache/tailctl/`)
//!   so both long-lived services and cold CLI calls (`tailctl status --json`) stay instant.

mod quota;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use crate::domain::TokenSummary;
use chrono::NaiveDate;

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
    entries: HashMap<NaiveDate, CachedSummary>,
    in_flight: HashSet<NaiveDate>,
}

impl CacheState {
    fn store(&mut self, date: NaiveDate, summary: TokenSummary) {
        self.entries.insert(
            date,
            CachedSummary {
                fetched_at: Instant::now(),
                summary,
            },
        );
        if self.entries.len() > 31
            && let Some((&oldest, _)) = self.entries.iter().min_by_key(|(_, e)| e.fetched_at)
        {
            self.entries.remove(&oldest);
        }
    }
}

#[derive(Clone)]
pub struct MagpieClient {
    config: Arc<MagpieConfig>,
    cache: Arc<Mutex<CacheState>>,
}

impl MagpieClient {
    pub fn new(config: MagpieConfig) -> Self {
        Self {
            config: Arc::new(config),
            cache: Arc::new(Mutex::new(CacheState::default())),
        }
    }

    fn unavailable(&self, date: NaiveDate, error: &str) -> TokenSummary {
        TokenSummary::unavailable(&date.to_string(), &self.config.source_label(), error)
    }

    fn refresh(&self, date: NaiveDate) -> TokenSummary {
        match self.fetch_summary(date) {
            Ok(summary) => {
                write_disk_cache(&self.config, &summary);
                summary
            }
            Err(error) => self.unavailable(date, &error),
        }
    }

    pub fn summary_nonblocking(&self, date: NaiveDate) -> TokenSummary {
        if !self.config.enabled {
            return self.unavailable(date, "已禁用 Magpie 采集");
        }
        let mut state = self.cache.lock().unwrap_or_else(|p| p.into_inner());
        let entry = state.entries.get(&date);
        let stale = entry.is_none_or(|e| e.fetched_at.elapsed() >= CACHE_TTL);
        let cached = entry.map(|e| e.summary.clone());
        let refresh = stale && state.in_flight.len() < 4 && state.in_flight.insert(date);
        drop(state);
        if refresh {
            let client = self.clone();
            thread::spawn(move || {
                let fresh = client.refresh(date);
                let mut state = client.cache.lock().unwrap_or_else(|p| p.into_inner());
                state.in_flight.remove(&date);
                if !fresh.available
                    && let Some(old) = state.entries.get_mut(&date)
                    && old.summary.available
                {
                    old.fetched_at = Instant::now();
                } else {
                    state.store(date, fresh);
                }
            });
        }
        cached
            .or_else(|| read_disk_cache(&self.config, date))
            .unwrap_or_else(|| self.unavailable(date, "正在同步 Magpie..."))
    }

    pub fn summary(&self, date: NaiveDate, force_refresh: bool) -> TokenSummary {
        if !self.config.enabled {
            return self.unavailable(date, "已禁用 Magpie 采集");
        }
        if !force_refresh {
            let state = self.cache.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(entry) = state.entries.get(&date) {
                if entry.fetched_at.elapsed() < CACHE_TTL {
                    return entry.summary.clone();
                }
            } else {
                drop(state);
                if let Some(summary) = read_disk_cache(&self.config, date) {
                    return summary;
                }
            }
        }
        let summary = self.refresh(date);
        self.cache
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .store(date, summary.clone());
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

        let mut summary: TokenSummary = serde_json::from_slice(&output.stdout)
            .map_err(|e| format!("解析 Magpie 输出失败: {e}"))?;
        summary.source = self.config.source_label();
        Ok(summary)
    }
}

fn cache_key(config: &MagpieConfig) -> u64 {
    let mut hash = DefaultHasher::new();
    (&config.host, &config.path).hash(&mut hash);
    if matches!(config.host.as_deref(), None | Some("local" | "localhost"))
        && std::path::Path::new(&config.path).is_relative()
    {
        std::env::current_dir().ok().hash(&mut hash);
    }
    hash.finish()
}

fn cache_file_path(config: &MagpieConfig) -> Option<PathBuf> {
    let base = std::env::var("XDG_CACHE_HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var("HOME")
                .ok()
                .map(|h| PathBuf::from(h).join(".cache"))
        })?;
    Some(base.join(format!("tailctl/magpie-{:016x}.json", cache_key(config))))
}

fn read_disk_cache(config: &MagpieConfig, date: NaiveDate) -> Option<TokenSummary> {
    let file = fs::File::open(cache_file_path(config)?).ok()?;
    let modified = file.metadata().ok()?.modified().ok()?;
    if SystemTime::now().duration_since(modified).ok()? >= CACHE_TTL {
        return None;
    }
    let summary: TokenSummary = serde_json::from_reader(std::io::BufReader::new(file)).ok()?;
    (summary.available
        && summary.date == date.to_string()
        && summary.source == config.source_label())
    .then_some(summary)
}

fn write_disk_cache(config: &MagpieConfig, summary: &TokenSummary) {
    let Some(path) = cache_file_path(config) else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(bytes) = serde_json::to_vec(summary) {
        let tmp = path.with_extension(format!(
            "tmp.{}.{:?}",
            std::process::id(),
            thread::current().id()
        ));
        if fs::write(&tmp, bytes)
            .and_then(|_| fs::rename(&tmp, &path))
            .is_err()
        {
            let _ = fs::remove_file(tmp);
        }
    }
}

#[test]
fn cache_separates_hosts_and_paths() {
    let mut config = MagpieConfig {
        host: Some("host-a".into()),
        path: "a".into(),
        enabled: true,
    };
    let first = cache_key(&config);
    config.path = "b".into();
    assert_ne!(first, cache_key(&config));
    config.path = "a".into();
    config.host = Some("host_a".into());
    assert_ne!(first, cache_key(&config));
}

#[test]
fn aggregates_split_records_and_unterminated_tail_once() {
    let path = std::env::temp_dir().join(format!("tailctl-usage-{}", std::process::id()));
    let mut data = String::from(r#"{"t": "2026-06-01T03:00:00", "in": 5, "padding":""#);
    data.push_str(&"x".repeat(256 * 1024));
    data.push_str(
        r#""}
invalid
{"t":"2026-06-02T05:00:00","out":7,"cache_read":2}"#,
    );
    fs::write(&path, data).unwrap();
    let client = MagpieClient::new(MagpieConfig {
        host: None,
        path: path.to_str().unwrap().into(),
        enabled: true,
    });
    let result = client.fetch_summary("2026-06-02".parse().unwrap());
    fs::remove_file(path).unwrap();
    let summary = result.unwrap();
    assert_eq!(summary.recent_days[5].total_tokens, 5);
    assert_eq!(summary.hourly_tokens[5], 9);
    assert_eq!(summary.requests, 1);
}

fn build_python_aggregator(path: &str, target_date: &str, dates: &[String]) -> String {
    let path_json = serde_json::to_string(path).unwrap_or_else(|_| "\"\"".to_owned());
    let target_json = serde_json::to_string(target_date).unwrap_or_else(|_| "\"\"".to_owned());
    let dates_json = serde_json::to_string(dates).unwrap_or_else(|_| "[]".to_owned());
    format!(
        r#"import json, os, sys
from collections import defaultdict
path, target, dates = {path_json}, {target_json}, {dates_json}
date_set = set(dates)
min_date = min(dates) if dates else target
if not os.path.isfile(path):
    sys.stderr.write("usage.jsonl not found: " + path); sys.exit(1)
def records(f):
    pos, carry = f.seek(0, 2), b""
    while pos:
        step = min(256 * 1024, pos)
        pos -= step
        f.seek(pos)
        lines = (f.read(step) + carry).split(b"\n")
        carry = lines[0] if pos else b""
        past = False
        for i in range(1 if pos else 0, len(lines)):
            raw = lines[i]
            if not raw: continue
            try: ev = json.loads(raw)
            except (ValueError, UnicodeError): continue
            ts = ev.get("t") if isinstance(ev, dict) else None
            if not isinstance(ts, str) or len(ts) < 13: continue
            day = ts[:10]
            if day in date_set: yield day, ts, ev
            elif day < min_date: past = True
        if past: break
req = tin = tout = cr = cw = 0
hourly = [0] * 24
models = defaultdict(lambda: [0] * 6)
agents = defaultdict(lambda: [0, 0])
daily = {{d: [0, 0] for d in dates}}
for day, ts, ev in records(open(path, "rb")):
    i_tok, o_tok = int(ev.get("in") or 0), int(ev.get("out") or 0)
    cr_tok, cw_tok = int(ev.get("cache_read") or 0), int(ev.get("cache_write") or 0)
    tot = i_tok + o_tok + cr_tok + cw_tok
    daily[day][0] += 1; daily[day][1] += tot
    if day != target: continue
    req += 1; tin += i_tok; tout += o_tok; cr += cr_tok; cw += cw_tok
    try:
        hr = int(ts[11:13])
        if 0 <= hr < 24: hourly[hr] += tot
    except Exception: pass
    mk = (ev.get("model") or ev.get("served") or "unknown", ev.get("provider") or "unknown")
    m = models[mk]
    m[0] += 1; m[1] += i_tok; m[2] += o_tok; m[3] += cr_tok; m[4] += cw_tok; m[5] += tot
    ak = ev.get("agent") or ev.get("callerKeyName") or "unknown"
    a = agents[ak]
    a[0] += 1; a[1] += tot
print(json.dumps({{
    "date": target, "source": "", "available": True,
    "requests": req, "input_tokens": tin, "output_tokens": tout,
    "cache_read_tokens": cr, "cache_write_tokens": cw, "total_tokens": tin + tout + cr + cw,
    "hourly_tokens": hourly,
    "models": [{{"model": k[0], "provider": k[1], "requests": v[0], "input_tokens": v[1], "output_tokens": v[2], "cache_read_tokens": v[3], "cache_write_tokens": v[4], "total_tokens": v[5]}} for k, v in sorted(models.items(), key=lambda kv: (-kv[1][5], kv[0][0]))[:20]],
    "agents": [{{"agent": k, "requests": v[0], "total_tokens": v[1]}} for k, v in sorted(agents.items(), key=lambda kv: (-kv[1][1], kv[0]))[:12]],
    "recent_days": [{{"date": d, "requests": daily[d][0], "total_tokens": daily[d][1]}} for d in dates],
}}))
"#
    )
}
