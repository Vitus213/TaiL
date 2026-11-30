//! aw-server-rust 656f3c97（ActivityWatch 0.13.2）的 heartbeat 用「最大 endtime」
//! 定位要改写的行，同一 endtime 的多条区间会被一起覆盖；因此窗口与 AFK 都走
//! /events 显式 ID upsert：首次插入取回 ID，之后按 ID replace 延长或裁剪。
//! 每次写入只尝试一次：结果不明即停止采集，不重试可能已成功的插入。

use std::collections::VecDeque;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Default, PartialEq, Serialize)]
pub(super) struct WindowData {
    pub app: String,
    pub title: String,
}

pub(super) enum Command {
    Window {
        start: DateTime<Utc>,
        end: DateTime<Utc>,
        data: Arc<WindowData>,
    },
    Afk {
        start: DateTime<Utc>,
        end: DateTime<Utc>,
        afk: bool,
    },
    RewindAfk {
        start: DateTime<Utc>,
        end: DateTime<Utc>,
    },
    Barrier,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Status {
    #[serde(rename = "afk")]
    Away,
    #[serde(rename = "not-afk")]
    Active,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
struct AfkData {
    status: Status,
}

#[derive(Deserialize)]
struct Stored {
    id: i64,
}

struct StoredWindow {
    id: i64,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
    data: Arc<WindowData>,
}

#[derive(Serialize, Deserialize)]
struct StoredAfk {
    id: i64,
    timestamp: DateTime<Utc>,
    duration: f64,
    data: AfkData,
}

impl StoredAfk {
    fn end(&self) -> DateTime<Utc> {
        self.timestamp
            + chrono::Duration::nanoseconds((self.duration * 1_000_000_000.0).round() as i64)
    }
}

struct Writer {
    agent: ureq::Agent,
    window_url: String,
    afk_url: String,
    window_events: String,
    afk_events: String,
    afk_latest: String,
    api_key: Option<String>,
    current: Option<StoredWindow>,
    history: VecDeque<StoredAfk>,
    retention: chrono::Duration,
    new_afk: bool,
    initialized_afk: bool,
}

fn seconds(start: DateTime<Utc>, end: DateTime<Utc>) -> Result<f64> {
    let ns = (end - start)
        .num_nanoseconds()
        .context("tracking interval out of range")?;
    ensure!(ns >= 0, "tracking interval moved backwards");
    Ok(ns as f64 / 1_000_000_000.0)
}

fn segment(value: &str) -> String {
    use std::fmt::Write;
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            // Writing to a String cannot fail.
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

impl Writer {
    fn new(server: &str, host: &str, idle_seconds: u32) -> Result<Self> {
        ensure!(!host.is_empty(), "hostname is empty");
        let root = format!("{}/api/0/buckets", server.trim_end_matches('/'));
        let window_url = format!("{root}/{}", segment(&format!("aw-watcher-window_{host}")));
        let afk_url = format!("{root}/{}", segment(&format!("aw-watcher-afk_{host}")));
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(3)))
            .max_redirects(0)
            .build()
            .into();
        let window_events = format!("{window_url}/events");
        let afk_events = format!("{afk_url}/events");
        let afk_latest = format!("{afk_url}/events?limit=1");
        let writer = Self {
            agent,
            window_url,
            afk_url,
            window_events,
            afk_events,
            afk_latest,
            api_key: std::env::var("AW_API_KEY")
                .ok()
                .map(|key| format!("Bearer {key}")),
            current: None,
            history: VecDeque::new(),
            retention: chrono::Duration::seconds(i64::from(idle_seconds) + 60),
            // Do not merge into an event from a previous process whose final
            // active interval might include unobserved downtime.
            new_afk: true,
            initialized_afk: false,
        };
        writer.bucket(&writer.window_url, "currentwindow", host)?;
        writer.bucket(&writer.afk_url, "afkstatus", host)?;
        Ok(writer)
    }

    fn bucket(&self, url: &str, event_type: &str, host: &str) -> Result<()> {
        let mut request = self.agent.post(url).header("Host", "localhost");
        if let Some(key) = &self.api_key {
            request = request.header("Authorization", key);
        }
        let mut response = request
            .send_json(json!({
                "type": event_type, "client": "tailctl", "hostname": host,
            }))
            .context("creating ActivityWatch bucket")?;
        // Existing buckets return 304, which is successful for this idempotent
        // create. Drain the body so the connection returns to the agent pool.
        response
            .body_mut()
            .read_to_vec()
            .context("reading bucket response")?;
        let mut request = self.agent.get(url).header("Host", "localhost");
        if let Some(key) = &self.api_key {
            request = request.header("Authorization", key);
        }
        let metadata: serde_json::Value = request
            .call()
            .context("reading ActivityWatch bucket")?
            .body_mut()
            .read_json()
            .context("invalid bucket metadata")?;
        ensure!(
            metadata.get("type").and_then(|v| v.as_str()) == Some(event_type)
                && metadata.get("hostname").and_then(|v| v.as_str()) == Some(host),
            "existing ActivityWatch bucket has incompatible type or hostname"
        );
        Ok(())
    }

    fn post<D: Serialize, R: serde::de::DeserializeOwned>(&self, url: &str, value: D) -> Result<R> {
        let mut request = self.agent.post(url).header("Host", "localhost");
        if let Some(key) = &self.api_key {
            request = request.header("Authorization", key);
        }
        request
            .send_json(value)
            .context("writing ActivityWatch event")?
            .body_mut()
            .read_json()
            .context("reading ActivityWatch event response")
    }

    fn remember(&mut self, event: StoredAfk) {
        let cutoff = event.end() - self.retention;
        if self.history.back().is_some_and(|last| last.id == event.id) {
            self.history.pop_back();
        }
        self.history.push_back(event);
        while self
            .history
            .front()
            .is_some_and(|first| first.end() < cutoff)
        {
            self.history.pop_front();
        }
    }

    fn window(
        &mut self,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
        data: &Arc<WindowData>,
    ) -> Result<()> {
        // 每个心跳只送 [cursor, now] 这一段；与当前事件数据相同且紧接其结尾时，
        // 视为同一事件并按 ID 延长，否则开启新事件。
        let current = self
            .current
            .as_ref()
            .filter(|current| current.data == *data && current.end == start);
        let (id, timestamp) = match current {
            Some(current) => (Some(current.id), current.start),
            None => (None, start),
        };
        #[derive(Serialize)]
        struct Update<'a> {
            id: Option<i64>,
            timestamp: DateTime<Utc>,
            duration: f64,
            data: &'a WindowData,
        }
        let update = Update {
            id,
            timestamp,
            duration: seconds(timestamp, end)?,
            data,
        };
        let mut events: Vec<Stored> = self.post(&self.window_events, [&update])?;
        ensure!(
            events.len() == 1,
            "ActivityWatch did not return the written window event"
        );
        let event = events.remove(0);
        ensure!(
            id.is_none_or(|id| event.id == id),
            "ActivityWatch changed the replaced window event ID"
        );
        self.current = Some(StoredWindow {
            id: event.id,
            start: timestamp,
            end,
            data: Arc::clone(data),
        });
        Ok(())
    }

    fn afk(&mut self, start: DateTime<Utc>, end: DateTime<Utc>, afk: bool) -> Result<()> {
        let status = if afk { Status::Away } else { Status::Active };
        if !self.initialized_afk {
            // Consult the previous process's actual last event. Never continue
            // it across downtime. If a small backwards clock adjustment left
            // its tail past this start, clip that tail before starting anew.
            let mut request = self.agent.get(&self.afk_latest).header("Host", "localhost");
            if let Some(key) = &self.api_key {
                request = request.header("Authorization", key);
            }
            let previous: Vec<StoredAfk> = request
                .call()
                .context("reading previous AFK event")?
                .body_mut()
                .read_json()
                .context("invalid previous AFK event")?;
            if let Some(mut event) = previous.into_iter().next()
                && event.timestamp < start
                && event.end() > start
            {
                event.duration = seconds(event.timestamp, start)?;
                let _: serde::de::IgnoredAny = self.post(&self.afk_events, [&event])?;
            }
            self.initialized_afk = true;
        }
        let continuing = !self.new_afk
            && self.history.back().is_some_and(|event| {
                event.data.status == status
                    && event.end() + chrono::Duration::milliseconds(1) >= start
                    && event.timestamp <= start
            });
        let (id, timestamp) = if continuing {
            let event = self.history.back().expect("current AFK event exists");
            (Some(event.id), event.timestamp)
        } else {
            (None, start)
        };
        #[derive(Serialize)]
        struct Update {
            id: Option<i64>,
            timestamp: DateTime<Utc>,
            duration: f64,
            data: AfkData,
        }
        let update = Update {
            id,
            timestamp,
            duration: seconds(timestamp, end)?,
            data: AfkData { status },
        };
        let mut events: Vec<StoredAfk> = self.post(&self.afk_events, [&update])?;
        ensure!(
            events.len() == 1,
            "ActivityWatch did not return the written AFK event"
        );
        let event = events.remove(0);
        ensure!(
            id.is_none_or(|id| event.id == id),
            "ActivityWatch changed the replaced AFK event ID"
        );
        self.new_afk = false;
        self.remember(event);
        Ok(())
    }

    fn rewind_afk(&mut self, start: DateTime<Utc>, end: DateTime<Utc>) -> Result<()> {
        // Only mutate IDs returned for this collector's own writes. Retain all
        // periods within the idle timeout, including short launcher/focus gaps.
        // This prevents an idle transition from leaving any speculative active
        // subperiod in the backdated interval.
        while self
            .history
            .back()
            .is_some_and(|event| event.end() >= start)
        {
            let mut event = self.history.pop_back().expect("history is nonempty");
            if event.timestamp < start {
                event.duration = seconds(event.timestamp, start)?;
                let _: serde::de::IgnoredAny = self.post(&self.afk_events, [&event])?;
                self.history.push_back(event);
                break;
            }
            let mut request = self
                .agent
                .delete(&format!("{}/events/{}", self.afk_url, event.id))
                .header("Host", "localhost");
            if let Some(key) = &self.api_key {
                request = request.header("Authorization", key);
            }
            request
                .call()
                .context("retracting speculative ActivityWatch AFK event")?
                .body_mut()
                .read_to_vec()
                .context("reading AFK deletion response")?;
        }
        // Explicit insert prevents merging with an old same-status event after
        // a clock discontinuity or a retracted latest event.
        self.new_afk = true;
        self.afk(start, end, true)
    }
}

pub(super) fn run(
    server: &str,
    host: &str,
    idle_seconds: u32,
    rx: mpsc::Receiver<Command>,
) -> Result<()> {
    let mut writer = Writer::new(server, host, idle_seconds)?;
    for command in rx {
        match command {
            Command::Window { start, end, data } => writer.window(start, end, &data)?,
            Command::Afk { start, end, afk } => writer.afk(start, end, afk)?,
            Command::RewindAfk { start, end } => writer.rewind_afk(start, end)?,
            Command::Barrier => {
                writer.new_afk = true;
                writer.history.clear();
            }
        }
    }
    Ok(())
}
