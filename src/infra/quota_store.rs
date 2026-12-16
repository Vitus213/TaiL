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
