//! Pure-Rust local Antigravity CLI (`agy`) token usage collector.
//!
//! Scans `<brain_dir>/*/.system_generated/logs/transcript.jsonl` with mtime pruning,
//! line-by-line streaming, BYOK (`/`) model deduplication, and a 20s in-memory TTL cache.

use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use chrono::{DateTime, Days, Local, LocalResult, NaiveDate, TimeZone, Timelike};

use crate::domain::{
    StoredDayBucket, TokenAgentUsage, TokenDayUsage, TokenHistorySummary, TokenModelUsage,
    TokenRange, TokenSummary,
};

const CACHE_TTL: Duration = Duration::from_secs(20);
const HISTORY_CACHE_TTL: Duration = Duration::from_secs(60);
const MAX_CACHE_ENTRIES: usize = 31;
const MAX_MODELS: usize = 20;
const SOURCE_LABEL: &str = "agy";
const PROVIDER_LABEL: &str = "antigravity";
const AGENT_LABEL: &str = "agy";

#[derive(Debug)]
struct CachedSummary {
    fetched_at: Instant,
    summary: TokenSummary,
}

#[derive(Debug, Default)]
struct CacheState {
    entries: HashMap<NaiveDate, CachedSummary>,
}

impl CacheState {
    fn get_fresh(&self, date: NaiveDate) -> Option<TokenSummary> {
        self.entries
            .get(&date)
            .filter(|entry| entry.fetched_at.elapsed() < CACHE_TTL)
            .map(|entry| entry.summary.clone())
    }

    fn store(&mut self, date: NaiveDate, summary: TokenSummary) {
        self.entries.insert(
            date,
            CachedSummary {
                fetched_at: Instant::now(),
                summary,
            },
        );
        if self.entries.len() > MAX_CACHE_ENTRIES
            && let Some((&oldest, _)) = self.entries.iter().min_by_key(|(_, e)| e.fetched_at)
        {
            self.entries.remove(&oldest);
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedTranscript {
    mtime_secs: u64,
    len: u64,
    days: BTreeMap<String, StoredDayBucket>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct AgyHistoryDisk {
    version: u8,
    files: BTreeMap<String, CachedTranscript>,
}

impl Default for AgyHistoryDisk {
    fn default() -> Self {
        Self {
            version: 1,
            files: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone)]
struct CachedAgyHistory {
    fetched_at: Instant,
    disk: AgyHistoryDisk,
}

#[derive(Clone, Debug)]
pub struct AgyTokenClient {
    brain_dir: Option<PathBuf>,
    cache: Arc<Mutex<CacheState>>,
    history_cache: Arc<Mutex<Option<CachedAgyHistory>>>,
}

impl AgyTokenClient {
    pub fn from_env() -> Self {
        if std::env::var("TAILCTL_AGY_DISABLE")
            .ok()
            .is_some_and(|v| is_disabled_value(&v))
        {
            return Self::with_dir(None);
        }
        let dir = std::env::var("TAILCTL_AGY_DIR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(|v| resolve_agy_dir(PathBuf::from(v)))
            .unwrap_or_else(default_brain_dir);
        Self::with_dir(Some(dir))
    }

    pub fn with_dir(brain_dir: Option<PathBuf>) -> Self {
        Self {
            brain_dir,
            cache: Arc::new(Mutex::new(CacheState::default())),
            history_cache: Arc::new(Mutex::new(None)),
        }
    }

    pub fn summary(&self, date: NaiveDate, force: bool) -> TokenSummary {
        let Some(brain_dir) = &self.brain_dir else {
            return TokenSummary::unavailable(&date.to_string(), SOURCE_LABEL, "已禁用");
        };
        if !force {
            let state = self.cache.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(cached) = state.get_fresh(date) {
                return cached;
            }
        }
        let summary = scan_brain_dir(brain_dir, date);
        self.cache
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .store(date, summary.clone());
        summary
    }

    pub fn history(&self, date: NaiveDate, range: TokenRange, force: bool) -> TokenHistorySummary {
        let Some(brain_dir) = &self.brain_dir else {
            return TokenHistorySummary::from_day_buckets(
                date,
                range,
                SOURCE_LABEL,
                false,
                Some("已禁用".into()),
                &BTreeMap::new(),
            );
        };
        if !brain_dir.is_dir() {
            return TokenHistorySummary::from_day_buckets(
                date,
                range,
                SOURCE_LABEL,
                false,
                Some("未找到 agy 数据".into()),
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
                    SOURCE_LABEL,
                    true,
                    None,
                    &flatten_history_files(&cached.disk.files),
                );
            }
        }
        let mut disk = read_agy_history_disk(brain_dir).unwrap_or_default();
        let mut current = BTreeMap::new();
        let Ok(entries) = fs::read_dir(brain_dir) else {
            return TokenHistorySummary::from_day_buckets(
                date,
                range,
                SOURCE_LABEL,
                false,
                Some("无法读取 agy 数据".into()),
                &BTreeMap::new(),
            );
        };
        for entry in entries.flatten() {
            let path = entry.path().join(".system_generated/logs/transcript.jsonl");
            let Ok(meta) = fs::metadata(&path) else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let rel = path
                .strip_prefix(brain_dir)
                .ok()
                .and_then(|value| value.to_str())
                .unwrap_or_default();
            let key = format!("{:016x}", fnv1a64(rel.as_bytes()));
            let mtime_secs = meta
                .modified()
                .ok()
                .and_then(|value| value.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |value| value.as_secs());
            let len = meta.len();
            let transcript = match disk
                .files
                .get(&key)
                .filter(|cached| cached.mtime_secs == mtime_secs && cached.len == len)
            {
                Some(cached) => cached.clone(),
                None => CachedTranscript {
                    mtime_secs,
                    len,
                    days: scan_transcript_history(&path),
                },
            };
            current.insert(key, transcript);
        }
        disk.files = current;
        let days = flatten_history_files(&disk.files);
        write_agy_history_disk(brain_dir, &disk);
        let result =
            TokenHistorySummary::from_day_buckets(date, range, SOURCE_LABEL, true, None, &days);
        self.history_cache
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .replace(CachedAgyHistory {
                fetched_at: Instant::now(),
                disk,
            });
        result
    }

    pub fn summary_nonblocking(&self, date: NaiveDate) -> TokenSummary {
        self.summary(date, false)
    }
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in bytes {
        hash = (hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3);
    }
    hash
}

fn agy_history_path(brain_dir: &Path) -> Option<PathBuf> {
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
        "tailctl/agy-history-{:016x}.json",
        fnv1a64(brain_dir.to_string_lossy().as_bytes())
    )))
}

fn read_agy_history_disk(brain_dir: &Path) -> Option<AgyHistoryDisk> {
    let file = File::open(agy_history_path(brain_dir)?).ok()?;
    let disk: AgyHistoryDisk = serde_json::from_reader(BufReader::new(file)).ok()?;
    (disk.version == 1).then_some(disk)
}

fn write_agy_history_disk(brain_dir: &Path, disk: &AgyHistoryDisk) {
    let Some(path) = agy_history_path(brain_dir) else {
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

fn flatten_history_files(
    files: &BTreeMap<String, CachedTranscript>,
) -> BTreeMap<String, StoredDayBucket> {
    let mut days: BTreeMap<String, StoredDayBucket> = BTreeMap::new();
    for transcript in files.values() {
        for (date, bucket) in &transcript.days {
            days.entry(date.clone()).or_default().merge(bucket);
        }
    }
    days
}

fn scan_transcript_history(path: &Path) -> BTreeMap<String, StoredDayBucket> {
    let Ok(file) = File::open(path) else {
        return BTreeMap::new();
    };
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    let mut line_buf = Vec::with_capacity(8 * 1024);
    let mut last_model: Option<String> = None;
    let mut days: BTreeMap<String, StoredDayBucket> = BTreeMap::new();
    loop {
        line_buf.clear();
        match reader.read_until(b'\n', &mut line_buf) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        let Ok(line) = std::str::from_utf8(&line_buf) else {
            continue;
        };
        if !line.contains("\"PLANNER_RESPONSE\"") && !line.contains("\"CHECKPOINT\"") {
            continue;
        }
        let Ok(record) = serde_json::from_str::<TranscriptLine>(line) else {
            continue;
        };
        let effective_model = match record.kind.as_str() {
            "PLANNER_RESPONSE" => {
                last_model = record
                    .model
                    .as_deref()
                    .map(str::trim)
                    .filter(|model| !model.is_empty())
                    .map(str::to_owned);
                last_model.as_deref()
            }
            "CHECKPOINT" => {
                if let Some(model) = record
                    .model
                    .as_deref()
                    .map(str::trim)
                    .filter(|model| !model.is_empty())
                {
                    last_model = Some(model.to_owned());
                }
                last_model.as_deref()
            }
            _ => continue,
        };
        if record.input_tokens.is_none()
            && record.output_tokens.is_none()
            && record.cache_read_tokens.is_none()
        {
            continue;
        }
        let Some(model) = effective_model.filter(|model| !model.is_empty() && !model.contains('/'))
        else {
            continue;
        };
        let Some(timestamp) = record.created_at.as_deref() else {
            continue;
        };
        let Ok(dt) = DateTime::parse_from_rfc3339(timestamp) else {
            continue;
        };
        let local = dt.with_timezone(&Local);
        days.entry(local.date_naive().to_string())
            .or_default()
            .add_event(
                local.hour() as usize,
                model,
                PROVIDER_LABEL,
                AGENT_LABEL,
                record.input_tokens.unwrap_or(0),
                record.output_tokens.unwrap_or(0),
                record.cache_read_tokens.unwrap_or(0),
                0,
            );
    }
    days
}

fn is_disabled_value(val: &str) -> bool {
    let trimmed = val.trim();
    trimmed == "1" || trimmed.eq_ignore_ascii_case("true") || trimmed.eq_ignore_ascii_case("yes")
}

fn resolve_agy_dir(dir: PathBuf) -> PathBuf {
    let nested = dir.join("brain");
    if nested.is_dir() { nested } else { dir }
}

fn default_brain_dir() -> PathBuf {
    std::env::var("HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .map(|h| PathBuf::from(h).join(".gemini/antigravity-cli/brain"))
        .unwrap_or_else(|| PathBuf::from(".gemini/antigravity-cli/brain"))
}

fn local_midnight_system_time(date: NaiveDate) -> Option<SystemTime> {
    let naive = date.and_hms_opt(0, 0, 0)?;
    let dt = match Local.from_local_datetime(&naive) {
        LocalResult::Single(dt) => dt,
        LocalResult::Ambiguous(early, _) => early,
        LocalResult::None => Local
            .from_local_datetime(&(naive - chrono::Duration::hours(2)))
            .earliest()?,
    };
    let secs = dt.timestamp();
    if secs >= 0 {
        Some(UNIX_EPOCH + Duration::from_secs(secs as u64))
    } else {
        UNIX_EPOCH.checked_sub(Duration::from_secs(secs.unsigned_abs()))
    }
}

#[derive(Deserialize)]
struct TranscriptLine {
    #[serde(rename = "type")]
    kind: String,
    created_at: Option<String>,
    model: Option<String>,
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    cache_read_tokens: Option<u64>,
}

#[derive(Default)]
struct ModelAccum {
    requests: u64,
    input_tokens: u64,
    output_tokens: u64,
    cache_read_tokens: u64,
    total_tokens: u64,
}

struct ScanAccum {
    target_date: NaiveDate,
    min_date: NaiveDate,
    requests: u64,
    input_tokens: u64,
    output_tokens: u64,
    cache_read_tokens: u64,
    total_tokens: u64,
    hourly_tokens: [u64; 24],
    models: HashMap<String, ModelAccum>,
    daily: HashMap<NaiveDate, (u64, u64)>,
}

impl ScanAccum {
    fn new(target_date: NaiveDate, min_date: NaiveDate) -> Self {
        Self {
            target_date,
            min_date,
            requests: 0,
            input_tokens: 0,
            output_tokens: 0,
            cache_read_tokens: 0,
            total_tokens: 0,
            hourly_tokens: [0; 24],
            models: HashMap::new(),
            daily: HashMap::new(),
        }
    }

    fn record_turn(
        &mut self,
        local_date: NaiveDate,
        local_hour: usize,
        model: &str,
        input: u64,
        output: u64,
        cache_read: u64,
    ) {
        if local_date < self.min_date || local_date > self.target_date {
            return;
        }
        let total = input.saturating_add(output).saturating_add(cache_read);

        let day_entry = self.daily.entry(local_date).or_insert((0, 0));
        day_entry.0 = day_entry.0.saturating_add(1);
        day_entry.1 = day_entry.1.saturating_add(total);

        if local_date != self.target_date {
            return;
        }

        self.requests = self.requests.saturating_add(1);
        self.input_tokens = self.input_tokens.saturating_add(input);
        self.output_tokens = self.output_tokens.saturating_add(output);
        self.cache_read_tokens = self.cache_read_tokens.saturating_add(cache_read);
        self.total_tokens = self.total_tokens.saturating_add(total);
        if local_hour < 24 {
            self.hourly_tokens[local_hour] = self.hourly_tokens[local_hour].saturating_add(total);
        }

        let m = self.models.entry(model.to_owned()).or_default();
        m.requests = m.requests.saturating_add(1);
        m.input_tokens = m.input_tokens.saturating_add(input);
        m.output_tokens = m.output_tokens.saturating_add(output);
        m.cache_read_tokens = m.cache_read_tokens.saturating_add(cache_read);
        m.total_tokens = m.total_tokens.saturating_add(total);
    }

    fn into_summary(self, dates: &[NaiveDate]) -> TokenSummary {
        let mut models: Vec<TokenModelUsage> = self
            .models
            .into_iter()
            .map(|(model, acc)| TokenModelUsage {
                model,
                provider: PROVIDER_LABEL.to_owned(),
                requests: acc.requests,
                input_tokens: acc.input_tokens,
                output_tokens: acc.output_tokens,
                cache_read_tokens: acc.cache_read_tokens,
                cache_write_tokens: 0,
                total_tokens: acc.total_tokens,
            })
            .collect();
        models.sort_unstable_by(|a, b| {
            b.total_tokens
                .cmp(&a.total_tokens)
                .then_with(|| b.requests.cmp(&a.requests))
                .then_with(|| a.model.cmp(&b.model))
        });
        models.truncate(MAX_MODELS);

        let agents = if self.requests > 0 {
            vec![TokenAgentUsage {
                agent: AGENT_LABEL.to_owned(),
                requests: self.requests,
                total_tokens: self.total_tokens,
            }]
        } else {
            Vec::new()
        };

        let recent_days = dates
            .iter()
            .map(|d| {
                let (requests, total_tokens) = self.daily.get(d).copied().unwrap_or((0, 0));
                TokenDayUsage {
                    date: d.to_string(),
                    requests,
                    total_tokens,
                    ..Default::default()
                }
            })
            .collect();

        TokenSummary {
            date: self.target_date.to_string(),
            source: SOURCE_LABEL.to_owned(),
            available: true,
            error: None,
            requests: self.requests,
            input_tokens: self.input_tokens,
            output_tokens: self.output_tokens,
            cache_read_tokens: self.cache_read_tokens,
            cache_write_tokens: 0,
            total_tokens: self.total_tokens,
            hourly_tokens: self.hourly_tokens,
            models,
            agents,
            recent_days,
        }
    }
}

fn scan_brain_dir(brain_dir: &Path, date: NaiveDate) -> TokenSummary {
    if !brain_dir.is_dir() {
        return TokenSummary::unavailable(&date.to_string(), SOURCE_LABEL, "未找到 agy 数据");
    }
    let Ok(entries) = fs::read_dir(brain_dir) else {
        return TokenSummary::unavailable(&date.to_string(), SOURCE_LABEL, "无法读取 agy 数据");
    };

    let dates: Vec<NaiveDate> = (0..7)
        .rev()
        .filter_map(|ago| date.checked_sub_days(Days::new(ago)))
        .collect();
    let min_date = dates.first().copied().unwrap_or(date);
    let mtime_cutoff = date
        .checked_sub_days(Days::new(7))
        .and_then(local_midnight_system_time);

    let mut accum = ScanAccum::new(date, min_date);
    let mut line_buf = Vec::with_capacity(8 * 1024);

    for entry in entries.flatten() {
        let transcript = entry
            .path()
            .join(".system_generated")
            .join("logs")
            .join("transcript.jsonl");
        let Ok(meta) = fs::metadata(&transcript) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        if let (Some(cutoff), Ok(mtime)) = (mtime_cutoff, meta.modified())
            && mtime < cutoff
        {
            continue;
        }
        scan_transcript_file(&transcript, &mut line_buf, &mut accum);
    }

    accum.into_summary(&dates)
}

fn scan_transcript_file(path: &Path, line_buf: &mut Vec<u8>, accum: &mut ScanAccum) {
    let Ok(file) = File::open(path) else {
        return;
    };
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    let mut last_model: Option<String> = None;

    loop {
        line_buf.clear();
        match reader.read_until(b'\n', line_buf) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        let Ok(line) = std::str::from_utf8(line_buf) else {
            continue;
        };
        if !line.contains("\"PLANNER_RESPONSE\"") && !line.contains("\"CHECKPOINT\"") {
            continue;
        }
        let Ok(record) = serde_json::from_str::<TranscriptLine>(line) else {
            continue;
        };

        let effective_model: Option<&str> = match record.kind.as_str() {
            "PLANNER_RESPONSE" => {
                last_model = record
                    .model
                    .as_deref()
                    .map(str::trim)
                    .filter(|m| !m.is_empty())
                    .map(str::to_owned);
                last_model.as_deref()
            }
            "CHECKPOINT" => {
                let explicit = record
                    .model
                    .as_deref()
                    .map(str::trim)
                    .filter(|m| !m.is_empty());
                if let Some(m) = explicit {
                    last_model = Some(m.to_owned());
                }
                last_model.as_deref()
            }
            _ => continue,
        };

        let has_tokens = record.input_tokens.is_some()
            || record.output_tokens.is_some()
            || record.cache_read_tokens.is_some();
        if !has_tokens {
            continue;
        }

        // CRITICAL BYOK dedup filter: skip missing/empty models and any slash-prefixed
        // BYOK model (e.g. `codex/gpt-6.3-astra`, `auto/glm-5.4`, `glm/glm-5.4`) so
        // Magpie-routed turns are never double-counted.
        let Some(model) = effective_model else {
            continue;
        };
        if model.is_empty() || model.contains('/') {
            continue;
        }

        let Some(ts) = record.created_at.as_deref() else {
            continue;
        };
        let Ok(dt) = DateTime::parse_from_rfc3339(ts) else {
            continue;
        };
        let local_dt = dt.with_timezone(&Local);
        let local_date = local_dt.date_naive();
        let local_hour = local_dt.hour() as usize;

        accum.record_turn(
            local_date,
            local_hour,
            model,
            record.input_tokens.unwrap_or(0),
            record.output_tokens.unwrap_or(0),
            record.cache_read_tokens.unwrap_or(0),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_SEQ: AtomicU64 = AtomicU64::new(1);

    struct TempBrain {
        root: PathBuf,
    }

    impl TempBrain {
        fn new(label: &str) -> Self {
            let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
            let root = std::env::temp_dir().join(format!(
                "tailctl-agy-tokens-{label}-{}-{seq}",
                std::process::id()
            ));
            fs::create_dir_all(&root).unwrap();
            Self { root }
        }

        fn path(&self) -> &Path {
            &self.root
        }

        fn write_transcript(&self, conv_id: &str, bytes: &[u8]) -> PathBuf {
            let logs = self
                .root
                .join(conv_id)
                .join(".system_generated")
                .join("logs");
            fs::create_dir_all(&logs).unwrap();
            let path = logs.join("transcript.jsonl");
            fs::write(&path, bytes).unwrap();
            path
        }

        fn write_ignored_files(&self, conv_id: &str, bytes: &[u8]) {
            let logs = self
                .root
                .join(conv_id)
                .join(".system_generated")
                .join("logs");
            let chunks = logs.join("chunks").join("transcript");
            fs::create_dir_all(&chunks).unwrap();
            fs::write(logs.join("transcript_full.jsonl"), bytes).unwrap();
            fs::write(chunks.join("0001.jsonl"), bytes).unwrap();
        }
    }

    impl Drop for TempBrain {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn utc_ts_for_local(date: NaiveDate, hour: u32, min: u32, sec: u32) -> String {
        let naive = date.and_hms_opt(hour, min, sec).unwrap();
        let local_dt: DateTime<Local> = match Local.from_local_datetime(&naive) {
            LocalResult::Single(dt) => dt,
            LocalResult::Ambiguous(dt, _) => dt,
            LocalResult::None => Local
                .from_local_datetime(&date.and_hms_opt((hour + 1) % 24, min, sec).unwrap())
                .earliest()
                .unwrap(),
        };
        local_dt.with_timezone(&Utc).to_rfc3339()
    }

    fn planner_line(
        ts: &str,
        model: &str,
        input: u64,
        output: u64,
        cache_read: u64,
        extra: &str,
    ) -> String {
        format!(
            r#"{{"type":"PLANNER_RESPONSE","status":"DONE","created_at":"{ts}","model":"{model}","input_tokens":{input},"output_tokens":{output},"cache_read_tokens":{cache_read}{extra}}}"#
        )
    }

    fn checkpoint_line(ts: &str, input: u64, output: u64, cache_read: u64) -> String {
        format!(
            r#"{{"type":"CHECKPOINT","status":"DONE","created_at":"{ts}","input_tokens":{input},"output_tokens":{output},"cache_read_tokens":{cache_read}}}"#
        )
    }

    #[test]
    fn aggregates_parent_and_subagent_disjoint_turns_ignoring_duplicates() {
        let brain = TempBrain::new("multi-conv");
        let today = Local::now().date_naive();
        let ts1 = utc_ts_for_local(today, 9, 15, 0);
        let ts2 = utc_ts_for_local(today, 14, 30, 0);

        let parent = format!(
            "{}\n{}\n",
            r#"{"type":"USER_INPUT","created_at":"2026-12-22T01:00:00Z","text":"secret prompt"}"#,
            planner_line(&ts1, "gemini-4-neon-high", 1_000, 200, 8_000, ""),
        );
        let child = format!(
            "{}\n",
            planner_line(&ts2, "claude-opus-5-5-high", 500, 300, 4_000, ""),
        );

        brain.write_transcript("11111111-parent-uuid", parent.as_bytes());
        brain.write_transcript("22222222-subagent-uuid", child.as_bytes());
        // Must be ignored (duplicate copies of transcript.jsonl)
        brain.write_ignored_files("11111111-parent-uuid", parent.as_bytes());
        brain.write_ignored_files("22222222-subagent-uuid", child.as_bytes());

        let client = AgyTokenClient::with_dir(Some(brain.path().to_path_buf()));
        let summary = client.summary(today, false);

        assert!(summary.available);
        assert_eq!(summary.source, "agy");
        assert_eq!(summary.error, None);
        assert_eq!(summary.requests, 2);
        assert_eq!(summary.input_tokens, 1_500);
        assert_eq!(summary.output_tokens, 500);
        assert_eq!(summary.cache_read_tokens, 12_000);
        assert_eq!(summary.cache_write_tokens, 0);
        assert_eq!(summary.total_tokens, 14_000);
        assert_eq!(summary.hourly_tokens[9], 9_200);
        assert_eq!(summary.hourly_tokens[14], 4_800);

        assert_eq!(summary.models.len(), 2);
        assert_eq!(summary.models[0].model, "gemini-4-neon-high");
        assert_eq!(summary.models[0].provider, "antigravity");
        assert_eq!(summary.models[0].requests, 1);
        assert_eq!(summary.models[0].total_tokens, 9_200);
        assert_eq!(summary.models[1].model, "claude-opus-5-5-high");
        assert_eq!(summary.models[1].provider, "antigravity");
        assert_eq!(summary.models[1].total_tokens, 4_800);

        assert_eq!(summary.agents.len(), 1);
        assert_eq!(summary.agents[0].agent, "agy");
        assert_eq!(summary.agents[0].requests, 2);
        assert_eq!(summary.agents[0].total_tokens, 14_000);
    }

    #[test]
    fn excludes_byok_models_and_handles_checkpoint_model_inheritance() {
        let brain = TempBrain::new("byok-checkpoint");
        let today = Local::now().date_naive();
        let ts = utc_ts_for_local(today, 10, 0, 0);

        let lines = [
            // Leading checkpoint before any PLANNER_RESPONSE: no model -> skip
            checkpoint_line(&ts, 111, 22, 333),
            // Native model -> count (1_000 + 200 + 4_000 = 5_200)
            planner_line(&ts, "gemini-4-neon-high", 1_000, 200, 4_000, ""),
            // Checkpoint inherits native model -> count (100 + 50 + 850 = 1_000)
            checkpoint_line(&ts, 100, 50, 850),
            // BYOK model -> skip
            planner_line(&ts, "codex/gpt-6.3-astra", 9_000, 1_000, 50_000, ""),
            // Checkpoint inherits BYOK model -> MUST skip
            checkpoint_line(&ts, 777, 88, 999),
            // Switch back to native, then aborted BYOK turn WITHOUT token fields
            planner_line(&ts, "gemini-4-carbon-high", 300, 100, 600, ""),
            format!(
                r#"{{"type":"PLANNER_RESPONSE","status":"CANCELED","created_at":"{ts}","model":"auto/glm-5.4"}}"#
            ),
            // Checkpoint immediately after aborted BYOK turn -> inherits auto/glm-5.4 -> MUST skip
            checkpoint_line(&ts, 444, 55, 666),
            // Empty model -> MUST skip
            planner_line(&ts, "", 555, 66, 777, ""),
            // Another BYOK slash model -> MUST skip
            planner_line(&ts, "glm/glm-5.4", 888, 99, 1_111, ""),
        ]
        .join("\n");

        brain.write_transcript("conv-byok", lines.as_bytes());

        let client = AgyTokenClient::with_dir(Some(brain.path().to_path_buf()));
        let summary = client.summary(today, false);

        assert!(summary.available);
        assert_eq!(summary.requests, 3);
        assert_eq!(summary.input_tokens, 1_400);
        assert_eq!(summary.output_tokens, 350);
        assert_eq!(summary.cache_read_tokens, 5_450);
        assert_eq!(summary.total_tokens, 7_200);
        assert_eq!(summary.models.len(), 2);
        assert_eq!(summary.models[0].model, "gemini-4-neon-high");
        assert_eq!(summary.models[0].requests, 2);
        assert_eq!(summary.models[0].total_tokens, 6_200);
        assert_eq!(summary.models[1].model, "gemini-4-carbon-high");
        assert_eq!(summary.models[1].requests, 1);
        assert_eq!(summary.models[1].total_tokens, 1_000);
    }

    #[test]
    fn tolerates_truncated_malformed_lines_invalid_utf8_and_aborted_turns() {
        let brain = TempBrain::new("resilience");
        let today = Local::now().date_naive();
        let ts = utc_ts_for_local(today, 11, 20, 0);

        let mut raw = Vec::new();
        raw.extend_from_slice(
            format!(
                r#"{{"type":"PLANNER_RESPONSE","status":"ERROR","created_at":"{ts}","model":"gemini-4-neon-high"}}"#
            )
            .as_bytes(),
        );
        raw.push(b'\n');
        raw.extend_from_slice(
            planner_line(&ts, "gemini-4-neon-high", 2_000, 400, 7_600, "").as_bytes(),
        );
        raw.push(b'\n');
        // Invalid UTF-8 bytes in a corrupted line
        raw.extend_from_slice(b"{\"type\":\"PLANNER_RESPONSE\",\"text\":\"\xff\xfe\"}\n");
        // Truncated trailing JSON line from concurrent agy write
        raw.extend_from_slice(
            br#"{"type":"PLANNER_RESPONSE","status":"DONE","created_at":"2026-12-22T03:00:00Z","model":"gemini-4-neon-high","input_tok"#,
        );

        brain.write_transcript("conv-corrupt", &raw);

        let client = AgyTokenClient::with_dir(Some(brain.path().to_path_buf()));
        let summary = client.summary(today, false);

        assert!(summary.available);
        assert_eq!(summary.requests, 1);
        assert_eq!(summary.input_tokens, 2_000);
        assert_eq!(summary.output_tokens, 400);
        assert_eq!(summary.cache_read_tokens, 7_600);
        assert_eq!(summary.total_tokens, 10_000);
    }

    #[test]
    fn buckets_local_day_hour_recent_7_days_and_cache_hit_ratio() {
        let brain = TempBrain::new("tz-7days");
        let today = Local::now().date_naive();
        let d_minus_6 = today.checked_sub_days(Days::new(6)).unwrap();
        let d_minus_7 = today.checked_sub_days(Days::new(7)).unwrap();
        let d_minus_2 = today.checked_sub_days(Days::new(2)).unwrap();

        let ts_today_early = utc_ts_for_local(today, 0, 15, 0);
        let ts_today_late = utc_ts_for_local(today, 23, 45, 0);
        let ts_d2 = utc_ts_for_local(d_minus_2, 12, 0, 0);
        let ts_d6 = utc_ts_for_local(d_minus_6, 8, 0, 0);
        let ts_d7 = utc_ts_for_local(d_minus_7, 23, 59, 0);

        let lines = [
            // Outside 7-day window (date - 7) -> excluded
            planner_line(&ts_d7, "gemini-4-neon-high", 50_000, 1_000, 50_000, ""),
            // Boundary day (date - 6) -> included in recent_days[0]
            planner_line(&ts_d6, "gemini-4-neon-high", 1_000, 500, 3_500, ""),
            // Mid window (date - 2) -> included in recent_days[4]
            planner_line(&ts_d2, "gemini-4-neon-high", 2_000, 500, 7_500, ""),
            // Target date hour 0 and hour 23
            planner_line(&ts_today_early, "gemini-4-neon-high", 1_000, 500, 9_000, ""),
            planner_line(&ts_today_late, "gemini-4-neon-high", 1_000, 500, 9_000, ""),
        ]
        .join("\n");

        brain.write_transcript("conv-tz", lines.as_bytes());

        let client = AgyTokenClient::with_dir(Some(brain.path().to_path_buf()));
        let summary = client.summary(today, false);

        assert!(summary.available);
        assert_eq!(summary.date, today.to_string());
        assert_eq!(summary.requests, 2);
        assert_eq!(summary.input_tokens, 2_000);
        assert_eq!(summary.output_tokens, 1_000);
        assert_eq!(summary.cache_read_tokens, 18_000);
        assert_eq!(summary.cache_write_tokens, 0);
        assert_eq!(summary.total_tokens, 21_000);
        assert_eq!(summary.hourly_tokens[0], 10_500);
        assert_eq!(summary.hourly_tokens[23], 10_500);
        assert_eq!(summary.hourly_tokens.iter().sum::<u64>(), 21_000);

        // cache_hit_ratio = cache_read / (uncached_input + cache_read) = 18000 / 20000 = 0.9
        assert!((summary.cache_hit_ratio() - 0.9).abs() < 1e-6);

        assert_eq!(summary.recent_days.len(), 7);
        assert_eq!(summary.recent_days[0].date, d_minus_6.to_string());
        assert_eq!(summary.recent_days[0].requests, 1);
        assert_eq!(summary.recent_days[0].total_tokens, 5_000);
        assert_eq!(summary.recent_days[4].date, d_minus_2.to_string());
        assert_eq!(summary.recent_days[4].requests, 1);
        assert_eq!(summary.recent_days[4].total_tokens, 10_000);
        assert_eq!(summary.recent_days[6].date, today.to_string());
        assert_eq!(summary.recent_days[6].requests, 2);
        assert_eq!(summary.recent_days[6].total_tokens, 21_000);
        // Days with zero traffic are still present with zeros
        assert_eq!(summary.recent_days[1].requests, 0);
        assert_eq!(summary.recent_days[1].total_tokens, 0);
    }

    #[test]
    fn disabled_and_missing_dir_return_unavailable_without_leaking_paths() {
        let today = Local::now().date_naive();

        let disabled = AgyTokenClient::with_dir(None);
        let s_disabled = disabled.summary(today, false);
        assert!(!s_disabled.available);
        assert_eq!(s_disabled.source, "agy");
        assert_eq!(s_disabled.error.as_deref(), Some("已禁用"));

        let secret_missing = PathBuf::from("/tmp/secret-user-path-never-exists-9f8e7d6c");
        let missing = AgyTokenClient::with_dir(Some(secret_missing));
        let s_missing = missing.summary(today, false);
        assert!(!s_missing.available);
        assert_eq!(s_missing.source, "agy");
        assert_eq!(s_missing.error.as_deref(), Some("未找到 agy 数据"));
        let serialized = serde_json::to_string(&s_missing).unwrap();
        assert!(!serialized.contains("secret-user-path"));
    }

    #[test]
    fn force_invalidates_ttl_cache_and_output_contains_zero_pii() {
        let brain = TempBrain::new("cache-pii");
        let today = Local::now().date_naive();
        let ts = utc_ts_for_local(today, 15, 0, 0);

        let line1 = planner_line(
            &ts,
            "gemini-4-neon-high",
            1_000,
            200,
            3_000,
            r#","response":"PRIVATE_PROMPT_BODY alice@example.com /home/alice/secret""#,
        );
        let conv_uuid = "9a8b7c6d-1234-5678-9abc-def012345678";
        brain.write_transcript(conv_uuid, format!("{line1}\n").as_bytes());

        let client = AgyTokenClient::with_dir(Some(brain.path().to_path_buf()));
        let first = client.summary_nonblocking(today);
        assert!(first.available);
        assert_eq!(first.total_tokens, 4_200);

        // Append a second turn on disk within the 20s TTL
        let line2 = planner_line(&ts, "gemini-4-neon-high", 500, 100, 400, "");
        brain.write_transcript(conv_uuid, format!("{line1}\n{line2}\n").as_bytes());

        // Non-forced call hits cache
        let cached = client.summary(today, false);
        assert_eq!(cached.total_tokens, 4_200);

        // Forced call bypasses cache and observes new turn
        let fresh = client.summary(today, true);
        assert_eq!(fresh.requests, 2);
        assert_eq!(fresh.total_tokens, 5_200);

        // Zero PII check on serialized summary
        let raw = serde_json::to_string(&fresh).unwrap();
        assert!(!raw.contains(conv_uuid));
        assert!(!raw.contains("PRIVATE_PROMPT_BODY"));
        assert!(!raw.contains("alice@example.com"));
        assert!(!raw.contains("/home/alice"));
        assert!(!raw.contains(&brain.path().to_string_lossy().to_string()));
    }

    #[test]
    fn mtime_pruning_skips_files_strictly_older_than_date_minus_7_days() {
        let brain = TempBrain::new("mtime");
        // Query a future date (+10 days from now): cutoff is (+3 days), strictly newer than
        // a file created right now, so mtime pruning must skip it.
        let future_date = Local::now().date_naive() + Days::new(10);
        let ts = utc_ts_for_local(future_date, 12, 0, 0);
        brain.write_transcript(
            "conv-old-mtime",
            planner_line(&ts, "gemini-4-neon-high", 1_000, 100, 900, "").as_bytes(),
        );

        let client = AgyTokenClient::with_dir(Some(brain.path().to_path_buf()));
        let summary = client.summary(future_date, false);
        assert!(summary.available);
        assert_eq!(summary.requests, 0);
        assert_eq!(summary.total_tokens, 0);
    }

    #[test]
    fn env_helpers_parse_disable_flags_and_resolve_nested_brain_dir() {
        assert!(is_disabled_value("1"));
        assert!(is_disabled_value("true"));
        assert!(is_disabled_value("TRUE"));
        assert!(is_disabled_value("Yes"));
        assert!(is_disabled_value(" yes "));
        assert!(!is_disabled_value("0"));
        assert!(!is_disabled_value("false"));
        assert!(!is_disabled_value(""));

        let base = TempBrain::new("resolve-dir");
        // Without `brain/` subdir, resolves to base directly
        assert_eq!(resolve_agy_dir(base.path().to_path_buf()), base.path());
        // With `brain/` subdir, resolves to `<dir>/brain`
        let nested = base.path().join("brain");
        fs::create_dir_all(&nested).unwrap();
        assert_eq!(resolve_agy_dir(base.path().to_path_buf()), nested);
    }

    #[test]
    fn caps_models_at_20_and_evicts_cache_above_31_dates() {
        let brain = TempBrain::new("caps");
        let today = Local::now().date_naive();
        let ts = utc_ts_for_local(today, 12, 0, 0);

        let lines: Vec<String> = (1..=25)
            .map(|i| planner_line(&ts, &format!("gemini-model-{i:02}"), i * 100, 10, 0, ""))
            .collect();
        brain.write_transcript("conv-many-models", lines.join("\n").as_bytes());

        let client = AgyTokenClient::with_dir(Some(brain.path().to_path_buf()));
        let summary = client.summary(today, false);
        assert!(summary.available);
        assert_eq!(summary.models.len(), 20);
        assert_eq!(summary.models[0].model, "gemini-model-25");
        assert_eq!(summary.models[19].model, "gemini-model-06");

        // Verify cache cap of 31 dates
        let mut cache = CacheState::default();
        for offset in 0..35u64 {
            let d = today.checked_sub_days(Days::new(offset)).unwrap();
            cache.store(d, TokenSummary::unavailable(&d.to_string(), "agy", "test"));
        }
        assert_eq!(cache.entries.len(), MAX_CACHE_ENTRIES);
    }

    #[test]
    fn incremental_history_reuses_files_prunes_deleted_and_hashes_paths() {
        let brain = TempBrain::new("history-cache");
        let today = Local::now().date_naive();
        let uuid = "conversation-secret-uuid";
        let path = brain.write_transcript(
            uuid,
            planner_line(
                &utc_ts_for_local(today, 8, 0, 0),
                "gemini-4-neon-high",
                10,
                20,
                30,
                "",
            )
            .as_bytes(),
        );
        let client = AgyTokenClient::with_dir(Some(brain.path().to_path_buf()));
        let first = client.history(today, TokenRange::Day, true);
        assert_eq!(first.total_tokens, 60);
        let cache_path = agy_history_path(brain.path()).unwrap();
        let raw = fs::read_to_string(&cache_path).unwrap();
        assert!(!raw.contains(uuid));
        assert!(!raw.contains(&brain.path().to_string_lossy().to_string()));
        assert!(raw.contains("files"));
        let second = client.history(today, TokenRange::Day, false);
        assert_eq!(second.total_tokens, 60);
        fs::write(
            &path,
            planner_line(
                &utc_ts_for_local(today, 8, 0, 0),
                "gemini-4-neon-high",
                200,
                20,
                30,
                "",
            )
            .as_bytes(),
        )
        .unwrap();
        let changed = client.history(today, TokenRange::Day, true);
        assert_eq!(changed.total_tokens, 250);
        fs::remove_file(path).unwrap();
        let deleted = client.history(today, TokenRange::Day, true);
        assert_eq!(deleted.total_tokens, 0);
        let _ = fs::remove_file(cache_path);
    }
}
