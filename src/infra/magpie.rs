//! Magpie token usage collector (local file or remote host over SSH, e.g. `j1900`).
//!
//! Features:
//! - Tail-chunk backward scan on `usage.jsonl` (stops early once past oldest requested date)
//! - Non-blocking in-memory TTL cache + lightweight disk cache (`~/.cache/tailctl/`)
//!   so both long-lived services and cold CLI calls (`tailctl status --json`) stay instant.

mod quota;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize};

use crate::domain::{StoredDayBucket, TokenHistorySummary, TokenRange, TokenSummary};
use chrono::{Local, NaiveDate};

const CACHE_TTL: Duration = Duration::from_secs(20);
const HISTORY_CACHE_TTL: Duration = Duration::from_secs(60);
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

#[derive(Debug, Clone, Serialize, Deserialize)]
struct HistoryDisk {
    version: u8,
    offset: u64,
    size: u64,
    days: BTreeMap<String, StoredDayBucket>,
}

impl Default for HistoryDisk {
    fn default() -> Self {
        Self {
            version: 1,
            offset: 0,
            size: 0,
            days: BTreeMap::new(),
        }
    }
}

#[derive(Clone)]
struct CachedHistoryStore {
    fetched_at: Instant,
    disk: HistoryDisk,
}

#[derive(Clone)]
pub struct MagpieClient {
    config: Arc<MagpieConfig>,
    cache: Arc<Mutex<CacheState>>,
    history_cache: Arc<Mutex<Option<CachedHistoryStore>>>,
}

impl MagpieClient {
    pub fn new(config: MagpieConfig) -> Self {
        Self {
            config: Arc::new(config),
            cache: Arc::new(Mutex::new(CacheState::default())),
            history_cache: Arc::new(Mutex::new(None)),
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

    pub fn history(&self, date: NaiveDate, range: TokenRange, force: bool) -> TokenHistorySummary {
        if !self.config.enabled {
            return TokenHistorySummary::from_day_buckets(
                date,
                range,
                self.config.source_label(),
                false,
                Some("已禁用 Magpie 采集".into()),
                &BTreeMap::new(),
            );
        }
        if !force {
            let state = self.history_cache.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(cached) = state
                .as_ref()
                .filter(|cached| cached.fetched_at.elapsed() < HISTORY_CACHE_TTL)
            {
                return TokenHistorySummary::from_day_buckets(
                    date,
                    range,
                    self.config.source_label(),
                    true,
                    None,
                    &cached.disk.days,
                );
            }
        }
        let mut disk = read_history_disk(&self.config).unwrap_or_default();
        let result = if matches!(
            self.config.host.as_deref(),
            None | Some("local" | "localhost")
        ) {
            refresh_local_history(&self.config.path, &mut disk, date).map(|_| ())
        } else {
            refresh_remote_history(&self.config, &mut disk)
        };
        let summary = match result {
            Ok(()) => {
                write_history_disk(&self.config, &disk);
                TokenHistorySummary::from_day_buckets(
                    date,
                    range,
                    self.config.source_label(),
                    true,
                    None,
                    &disk.days,
                )
            }
            Err(error) => TokenHistorySummary::from_day_buckets(
                date,
                range,
                self.config.source_label(),
                false,
                Some(error),
                &disk.days,
            ),
        };
        self.history_cache
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .replace(CachedHistoryStore {
                fetched_at: Instant::now(),
                disk,
            });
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

fn history_cache_key(config: &MagpieConfig) -> u64 {
    cache_key(config)
}

fn history_file_path(config: &MagpieConfig) -> Option<PathBuf> {
    let base = std::env::var("XDG_CACHE_HOME")
        .ok()
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var("HOME")
                .ok()
                .map(|home| PathBuf::from(home).join(".cache"))
        })?;
    Some(base.join(format!(
        "tailctl/magpie-history-{:016x}.json",
        history_cache_key(config)
    )))
}

fn read_history_disk(config: &MagpieConfig) -> Option<HistoryDisk> {
    let file = fs::File::open(history_file_path(config)?).ok()?;
    let disk: HistoryDisk = serde_json::from_reader(std::io::BufReader::new(file)).ok()?;
    (disk.version == 1).then_some(disk)
}

fn write_history_disk(config: &MagpieConfig, disk: &HistoryDisk) {
    let Some(path) = history_file_path(config) else {
        return;
    };
    let Some(parent) = path.parent() else {
        return;
    };
    if fs::create_dir_all(parent).is_err() {
        return;
    }
    let Ok(bytes) = serde_json::to_vec(disk) else {
        return;
    };
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    if fs::write(&tmp, bytes).is_ok() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
        }
        if fs::rename(&tmp, &path).is_ok() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
            }
            return;
        }
    }
    let _ = fs::remove_file(tmp);
}

fn refresh_local_history(
    path: &str,
    disk: &mut HistoryDisk,
    anchor: NaiveDate,
) -> Result<bool, String> {
    let mut file =
        fs::File::open(path).map_err(|error| format!("无法读取 Magpie 历史: {error}"))?;
    let file_size = file.metadata().map_err(|error| error.to_string())?.len();
    let reset = file_size < disk.offset;
    let start = if reset { 0 } else { disk.offset };
    file.seek(SeekFrom::Start(start))
        .map_err(|error| error.to_string())?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    let complete_len = bytes
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map(|index| index + 1)
        .unwrap_or(0);
    let mut delta = BTreeMap::new();
    for line in bytes[..complete_len]
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
    {
        record_magpie_line(line, &mut delta);
    }
    if reset {
        disk.days.clear();
    }
    for (date, bucket) in delta {
        disk.days.entry(date).or_default().merge(&bucket);
    }
    disk.offset = start.saturating_add(complete_len as u64);
    disk.size = file_size;
    prune_old_hourly(&mut disk.days, anchor);
    Ok(reset)
}

fn record_magpie_line(line: &[u8], days: &mut BTreeMap<String, StoredDayBucket>) {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(line) else {
        return;
    };
    let Some(object) = value.as_object() else {
        return;
    };
    let Some(timestamp) = object.get("t").and_then(serde_json::Value::as_str) else {
        return;
    };
    if timestamp.len() < 13 {
        return;
    }
    let date = &timestamp[..10];
    let hour = timestamp[11..13].parse::<usize>().unwrap_or(24);
    let input = object
        .get("in")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0);
    let output = object
        .get("out")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0);
    let cache_read = object
        .get("cache_read")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0);
    let cache_write = object
        .get("cache_write")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0);
    let model = object
        .get("model")
        .or_else(|| object.get("served"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or("unknown");
    let provider = object
        .get("provider")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("unknown");
    let agent = object
        .get("agent")
        .or_else(|| object.get("callerKeyName"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or("unknown");
    days.entry(date.to_owned()).or_default().add_event(
        hour,
        model,
        provider,
        agent,
        input,
        output,
        cache_read,
        cache_write,
    );
}

fn prune_old_hourly(days: &mut BTreeMap<String, StoredDayBucket>, anchor: NaiveDate) {
    let cutoff = anchor
        .checked_sub_days(chrono::Days::new(13))
        .unwrap_or(anchor);
    for (date, bucket) in days.iter_mut() {
        if date
            .parse::<NaiveDate>()
            .ok()
            .is_some_and(|day| day < cutoff)
        {
            bucket.hourly_tokens = [0; 24];
        }
    }
}

#[derive(Debug, Deserialize)]
struct RemoteHistoryResult {
    new_offset: u64,
    file_size: u64,
    reset: bool,
    delta_days: BTreeMap<String, StoredDayBucket>,
}

fn refresh_remote_history(config: &MagpieConfig, disk: &mut HistoryDisk) -> Result<(), String> {
    let script = build_python_history_parser(&config.path, disk.offset);
    let offset = disk.offset.to_string();
    let output = Command::new("ssh")
        .args([
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectTimeout=3",
            "-o",
            "StrictHostKeyChecking=accept-new",
            config.host.as_deref().unwrap_or_default(),
            "python3",
            "-",
            &offset,
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .and_then(|mut child| {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(script.as_bytes());
            }
            child.wait_with_output()
        })
        .map_err(|error| format!("无法执行 Magpie 历史 ssh: {error}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    let result: RemoteHistoryResult = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("解析 Magpie 历史失败: {error}"))?;
    if result.reset {
        disk.days.clear();
    }
    for (date, bucket) in result.delta_days {
        disk.days.entry(date).or_default().merge(&bucket);
    }
    disk.offset = result.new_offset;
    disk.size = result.file_size;
    prune_old_hourly(&mut disk.days, Local::now().date_naive());
    Ok(())
}

fn build_python_history_parser(path: &str, offset: u64) -> String {
    let path_json = serde_json::to_string(path).unwrap_or_else(|_| "\"\"".into());
    format!(
        r#"import json, os, sys
path={path_json}
last=int(sys.argv[1]) if len(sys.argv)>1 else {offset}
size=os.path.getsize(path)
reset=size < last
start=0 if reset else last
with open(path,'rb') as f:
    f.seek(start); data=f.read()
end=data.rfind(b'\n')+1
rows={{}}
for raw in data[:end].split(b'\n'):
    if not raw: continue
    try: ev=json.loads(raw)
    except Exception: continue
    ts=ev.get('t') if isinstance(ev,dict) else None
    if not isinstance(ts,str) or len(ts)<13: continue
    d=ts[:10]; h=int(ts[11:13]) if ts[11:13].isdigit() else 24
    i=int(ev.get('in') or 0); o=int(ev.get('out') or 0); r=int(ev.get('cache_read') or 0); w=int(ev.get('cache_write') or 0); total=i+o+r+w
    b=rows.setdefault(d,{{'requests':0,'input_tokens':0,'output_tokens':0,'cache_read_tokens':0,'cache_write_tokens':0,'total_tokens':0,'hourly_tokens':[0]*24,'models':[],'agents':[],'_models':{{}},'_agents':{{}}}})
    b['requests']+=1; b['input_tokens']+=i; b['output_tokens']+=o; b['cache_read_tokens']+=r; b['cache_write_tokens']+=w; b['total_tokens']+=total
    if h<24: b['hourly_tokens'][h]+=total
    model=ev.get('model') or ev.get('served') or 'unknown'; provider=ev.get('provider') or 'unknown'; agent=ev.get('agent') or ev.get('callerKeyName') or 'unknown'
    mk=(model,provider); m=b['_models'].setdefault(mk,[0,0,0,0,0,0]); m[0]+=1; m[1]+=i; m[2]+=o; m[3]+=r; m[4]+=w; m[5]+=total
    a=b['_agents'].setdefault(agent,[0,0]); a[0]+=1; a[1]+=total
for b in rows.values():
    b['models']=[{{'model':k[0],'provider':k[1],'requests':v[0],'input_tokens':v[1],'output_tokens':v[2],'cache_read_tokens':v[3],'cache_write_tokens':v[4],'total_tokens':v[5]}} for k,v in b.pop('_models').items()]
    b['agents']=[{{'agent':k,'requests':v[0],'total_tokens':v[1]}} for k,v in b.pop('_agents').items()]
print(json.dumps({{'new_offset':start+end,'file_size':size,'reset':reset,'delta_days':rows}},separators=(',',':')))
"#
    )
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

#[test]
fn incremental_history_keeps_partial_lines_and_resets_after_truncate() {
    let root = std::env::temp_dir().join(format!("tailctl-magpie-history-{}", std::process::id()));
    let path = root.join("usage.jsonl");
    let _ = fs::create_dir_all(&root);
    let today = Local::now().date_naive();
    let first = format!(r#"{{"t":"{today}T03:00:00","in":1,"out":2,"cache_read":3,"model":"m"}}"#);
    let partial =
        format!(r#"{{"t":"{today}T04:00:00","in":10,"out":20,"cache_read":30,"model":"m""#);
    fs::write(&path, format!("{first}\n{partial}")).unwrap();
    let mut disk = HistoryDisk::default();
    assert!(!refresh_local_history(path.to_str().unwrap(), &mut disk, today).unwrap());
    assert_eq!(disk.days[&today.to_string()].total_tokens, 6);
    let old_offset = disk.offset;
    let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
    file.write_all(b"}\n").unwrap();
    assert!(!refresh_local_history(path.to_str().unwrap(), &mut disk, today).unwrap());
    assert_eq!(disk.offset > old_offset, true);
    assert_eq!(disk.days[&today.to_string()].total_tokens, 66);
    fs::write(
        &path,
        format!("{{\"t\":\"{today}T05:00:00\",\"in\":4,\"out\":0,\"cache_read\":0}}\n"),
    )
    .unwrap();
    assert!(refresh_local_history(path.to_str().unwrap(), &mut disk, today).unwrap());
    assert_eq!(disk.days.len(), 1);
    assert_eq!(disk.days[&today.to_string()].total_tokens, 4);
    let _ = fs::remove_dir_all(root);
}
