//! Date-partitioned local snapshots, independent of the HTTP and token caches.
use crate::domain::quota::{QuotaDay, QuotaWindow};
use anyhow::{Context, Result};
use chrono::{Local, NaiveDate};
use std::fs::{self, File};
use std::io::{BufWriter, ErrorKind, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::PathBuf;

pub const ANTIGRAVITY: &str = "antigravity";

fn directory(source: &str) -> Result<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".local/state")))
        .context("找不到本机状态目录")?;
    Ok(base.join("tailctl").join(source))
}

/// One submission per confirmed snapshot even across processes or a lost SSH reply.
pub fn claim_reset(source: &str, target: &str) -> Result<()> {
    let dir = directory(source)?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    File::options()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(dir.join(format!(".reset-{target}")))?;
    Ok(())
}

pub fn history(source: &str, date: NaiveDate) -> Result<Option<QuotaDay>> {
    match fs::read(directory(source)?.join(format!("{date}.json"))) {
        Ok(bytes) => Ok(Some(
            serde_json::from_slice(&bytes).context("额度记录损坏")?,
        )),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

pub fn latest_history(source: &str, on_or_before: NaiveDate) -> Result<Option<QuotaDay>> {
    let dir = directory(source)?;
    let exact = dir.join(format!("{on_or_before}.json"));
    if let Ok(bytes) = fs::read(&exact)
        && let Ok(day) = serde_json::from_slice::<QuotaDay>(&bytes)
    {
        return Ok(Some(day));
    }
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let mut candidates: Vec<(NaiveDate, PathBuf)> = entries
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                return None;
            }
            let stem = path.file_stem().and_then(|s| s.to_str())?;
            if stem.len() != 10 {
                return None;
            }
            let date = NaiveDate::parse_from_str(stem, "%Y-%m-%d").ok()?;
            (date <= on_or_before).then_some((date, path))
        })
        .collect();
    candidates.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, path) in candidates {
        if let Ok(bytes) = fs::read(&path)
            && let Ok(day) = serde_json::from_slice::<QuotaDay>(&bytes)
        {
            return Ok(Some(day));
        }
    }
    Ok(None)
}

pub fn record(source: &str, windows: Vec<QuotaWindow>, passive: bool) -> Result<QuotaDay> {
    let dir = directory(source)?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    // Serialize the short read/merge/rename step across GUI, CLI and status lines.
    let lock = File::open(&dir)?;
    lock.lock()?;
    let now = Local::now().fixed_offset();
    let date = now.date_naive();
    let path = dir.join(format!("{date}.json"));
    let mut day = QuotaDay {
        first_observed_at: now,
        observed_at: now,
        windows,
    };
    if let Some(old) = history(source, date)? {
        // agy can send unchanged session data several times per second.
        if passive
            && (now - old.observed_at).num_seconds() < 60
            && day.windows.len() == old.windows.len()
            && day
                .windows
                .iter()
                .zip(&old.windows)
                .all(|(a, b)| a.id == b.id && a.balance == b.balance)
        {
            return Ok(old);
        }
        day.accumulate(&old, passive);
    }
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    let file = File::options()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)?;
    let save = || -> Result<()> {
        let mut writer = BufWriter::new(file);
        serde_json::to_writer(&mut writer, &day)?;
        writer.flush()?;
        fs::rename(&tmp, path)?;
        Ok(())
    };
    if let Err(error) = save() {
        let _ = fs::remove_file(tmp);
        return Err(error);
    }
    Ok(day)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::quota::Balance;
    use chrono::TimeZone;

    fn sample_day(date: NaiveDate, fraction: f64) -> QuotaDay {
        let observed = Local
            .with_ymd_and_hms(date.year(), date.month(), date.day(), 12, 0, 0)
            .single()
            .unwrap()
            .fixed_offset();
        QuotaDay {
            first_observed_at: observed,
            observed_at: observed,
            windows: vec![QuotaWindow {
                id: "gemini-weekly".into(),
                group: "Gemini Models".into(),
                window: "weekly".into(),
                balance: Balance {
                    remaining_fraction: Some(fraction),
                    ..Default::default()
                },
                ..Default::default()
            }],
        }
    }

    use chrono::Datelike;

    #[test]
    fn latest_history_hits_exact_falls_back_across_midnight_ignores_future_and_empty() {
        if std::env::var_os("TAIL_TEST_QUOTA_STORE_CHILD").is_none() {
            let root = std::env::temp_dir()
                .join(format!("tailctl-quota-store-test-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(&root).unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "infra::quota_store::tests::latest_history_hits_exact_falls_back_across_midnight_ignores_future_and_empty",
                ])
                .env("TAIL_TEST_QUOTA_STORE_CHILD", "1")
                .env("XDG_STATE_HOME", &root)
                .status()
                .unwrap();
            let _ = fs::remove_dir_all(&root);
            assert!(status.success(), "quota_store child test failed");
            return;
        }

        let today = NaiveDate::from_ymd_opt(2026, 12, 22).unwrap();
        let yesterday = NaiveDate::from_ymd_opt(2026, 12, 21).unwrap();
        let older = NaiveDate::from_ymd_opt(2026, 12, 19).unwrap();
        let future = NaiveDate::from_ymd_opt(2026, 12, 25).unwrap();

        // Missing directory -> Ok(None)
        assert!(latest_history("missing-source", today).unwrap().is_none());

        // Empty directory -> Ok(None)
        let dir = directory("test-source").unwrap();
        fs::create_dir_all(&dir).unwrap();
        assert!(latest_history("test-source", today).unwrap().is_none());

        // Only future date and non-date files -> Ok(None)
        fs::write(
            dir.join(format!("{future}.json")),
            serde_json::to_vec(&sample_day(future, 0.99)).unwrap(),
        )
        .unwrap();
        fs::write(dir.join("notes.json"), b"{}").unwrap();
        fs::write(dir.join(".reset-deadbeef"), b"").unwrap();
        fs::write(dir.join("2026-12-22.tmp.999"), b"partial").unwrap();
        assert!(latest_history("test-source", today).unwrap().is_none());

        // Cross-midnight fallback picks newest <= today (yesterday over older, ignoring future)
        fs::write(
            dir.join(format!("{older}.json")),
            serde_json::to_vec(&sample_day(older, 0.30)).unwrap(),
        )
        .unwrap();
        fs::write(
            dir.join(format!("{yesterday}.json")),
            serde_json::to_vec(&sample_day(yesterday, 0.55)).unwrap(),
        )
        .unwrap();
        let fallback = latest_history("test-source", today)
            .unwrap()
            .expect("expected fallback to yesterday");
        assert_eq!(fallback.observed_at.date_naive(), yesterday);
        assert_eq!(fallback.windows[0].balance.remaining_fraction, Some(0.55));

        // Exact date hit takes fast path over yesterday
        fs::write(
            dir.join(format!("{today}.json")),
            serde_json::to_vec(&sample_day(today, 0.80)).unwrap(),
        )
        .unwrap();
        let exact = latest_history("test-source", today)
            .unwrap()
            .expect("expected exact today hit");
        assert_eq!(exact.observed_at.date_naive(), today);
        assert_eq!(exact.windows[0].balance.remaining_fraction, Some(0.80));
    }
}
