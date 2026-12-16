use super::{Card, Gateway, MagpieClient, quota_store, timestamp};
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Utc};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::Stdio;

const CHANGED: &str = "账号、卡片或额度已变化，未用卡";
const UNKNOWN: &str = "用卡结果未知，请核对 Magpie";

impl Card {
    // Fetching the native prompt can take long enough to cross a window boundary.
    fn current_at(&self, now: i64) -> bool {
        self.until
            .as_deref()
            .is_none_or(|raw| timestamp(Some(raw)).is_some_and(|t| t > now))
            && self
                .windows
                .iter()
                .all(|w| w.reset.is_none_or(|t| t.timestamp() > now))
    }

    // This is a snapshot comparison key, never a login or a substitute for confirmation.
    pub(super) fn reset_target(&self, now: i64) -> Option<String> {
        let resets = self.resets.as_ref()?;
        let cards = resets.each.as_ref()?;
        let first = cards.first()?;
        let id = first.id.as_deref()?;
        if self.provider != "codex"
            || self.kind != "subscription"
            || self.user.is_empty()
            || self.user.starts_with('-')
            || self.user == "help"
            || self.user.chars().any(char::is_control)
            || id.is_empty()
            || resets.count? as usize != cards.len()
            || self.windows.is_empty()
            || self.error.as_deref().is_some_and(|e| !e.is_empty())
            || !self.current_at(now)
        {
            return None;
        }
        // Magpie orders Each soonest first, followed by non-expiring cards.
        let earliest = match first.until.as_deref() {
            Some(raw) => Some(timestamp(Some(raw))?),
            None => None,
        };
        if earliest.is_some_and(|t| t <= now)
            || resets
                .until
                .as_deref()
                .is_some_and(|raw| timestamp(Some(raw)) != earliest)
            || cards
                .iter()
                .skip(1)
                .filter_map(|c| timestamp(c.until.as_deref()))
                .any(|next| earliest.is_none_or(|t| next < t))
        {
            return None;
        }
        let mut h = DefaultHasher::new();
        (&self.user, &self.until, id, &first.until, resets.count).hash(&mut h);
        for w in &self.windows {
            (
                &w.name,
                w.reset,
                w.remaining.map(f64::to_bits),
                w.used.map(f64::to_bits),
            )
                .hash(&mut h);
        }
        Some(format!("{:016x}", h.finish()))
    }

    // The CLI pins the actual credit before prompting. Do not use --yes: another
    // process could have spent card 1 since the gateway snapshot was fetched.
    fn matches_prompt(&self, text: &[u8], now: DateTime<Utc>) -> bool {
        if !self.current_at(now.timestamp()) {
            return false;
        }
        let Some(resets) = &self.resets else {
            return false;
        };
        let Some(first) = resets.each.as_deref().and_then(|each| each.first()) else {
            return false;
        };
        let Some(count) = resets.count else {
            return false;
        };
        let expiration = if let Some(raw) = &first.until {
            let Ok(time) = DateTime::parse_from_rfc3339(raw) else {
                return false;
            };
            let time = time.with_timezone(&Utc);
            if time <= now {
                return false;
            }
            let format = match (time.date_naive() - now.date_naive()).num_days() {
                0 => "%H:%M",
                1 => "tomorrow %H:%M",
                2..=6 => "%a %H:%M",
                _ => "%b %-d %H:%M",
            };
            format!("runs out {}", time.format(format))
        } else {
            "never runs out".into()
        };
        let plural = if count == 1 { "" } else { "s" };
        text == format!("Spend one of its {count} reset{plural} (reset 1, which {expiration}) on {}, starting its current windows again? It can't be undone. [y/N]", self.user).as_bytes()
    }
}

impl MagpieClient {
    pub fn use_codex_reset(&self, target: &str) -> Result<()> {
        let source = self.quota_source().context("Magpie 未启用，未用卡")?;
        let data = self.gateway_quotas().ok().context("无法核对额度，未用卡")?;
        let snapshot: Gateway = serde_json::from_slice(&data).ok().context(CHANGED)?;
        let now = Utc::now().timestamp();
        let card = snapshot
            .data
            .iter()
            .find(|c| c.reset_target(now).as_deref() == Some(target))
            .context(CHANGED)?;
        ensure!(
            snapshot
                .data
                .iter()
                .filter(|q| q.provider == "codex" && q.user.eq_ignore_ascii_case(&card.user))
                .count()
                == 1,
            CHANGED
        );

        // Pass the login as data over stdin, never as part of an SSH command string.
        let mut cmd = self.host_command("27s");
        let remote = self.remote_host().is_some();
        if remote {
            cmd.arg(
                "IFS= read -r account && exec env TZ=UTC magpie quota reset \"$account\" --card 1",
            );
        } else {
            cmd.env("TZ", "UTC")
                .args(["magpie", "quota", "reset", &card.user, "--card", "1"]);
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()
            .context("无法启动 Magpie，未用卡")?;
        let mut input = child.stdin.take().unwrap();
        let mut authorize = || -> Result<()> {
            if remote {
                writeln!(input, "{}", card.user).ok().context(CHANGED)?;
            }
            let mut prompt = Vec::new();
            BufReader::new(child.stdout.as_mut().unwrap().take(2048))
                .read_until(b']', &mut prompt)
                .ok()
                .context(CHANGED)?;
            ensure!(card.matches_prompt(&prompt, Utc::now()), CHANGED);
            quota_store::claim_reset(&source, target)
                .ok()
                .context("无法重复提交，请核对卡片")?;
            input.write_all(b"y\n").ok().context(UNKNOWN)
        };
        let sent = authorize();
        drop(input);
        let result = child.wait_with_output();
        sent?;
        let output = result.ok().context(UNKNOWN)?;
        if !output.status.success() || !output.stdout.ends_with(b"started again\n") {
            bail!(UNKNOWN);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_reset_or_subscription_expiry_while_waiting_cancels_the_prompt() {
        let mut card: Card = serde_json::from_str(
            r#"{"provider":"codex","user":"first@example.com",
            "windows":[{"name":"7 days","resetsAt":"2030-01-02T01:00:00Z"}],
            "resets":{"count":1,"each":[{"id":"credit"}]}}"#,
        )
        .unwrap();
        let prompt = b"Spend one of its 1 reset (reset 1, which never runs out) on first@example.com, starting its current windows again? It can't be undone. [y/N]";
        let before = "2030-01-02T00:59:59Z".parse().unwrap();
        let after = "2030-01-02T01:00:00Z".parse().unwrap();
        assert!(card.matches_prompt(prompt, before));
        assert!(!card.matches_prompt(prompt, after));
        card.windows[0].reset = None;
        card.until = Some("2030-01-02T01:00:00Z".into());
        assert!(card.matches_prompt(prompt, before));
        assert!(!card.matches_prompt(prompt, after));
    }

    #[test]
    fn codex_reset_prompt_must_match_account_count_card_and_deadline() {
        let card: Card = serde_json::from_str(
            r#"{"provider":"codex","user":"first@example.com",
            "resets":{"count":1,"each":[{"id":"credit","until":"2030-01-02T12:30:00+08:00"}]}}"#,
        )
        .unwrap();
        let prompt = "Spend one of its 1 reset (reset 1, which runs out tomorrow 04:30) on first@example.com, starting its current windows again? It can't be undone. [y/N]";
        let now = "2030-01-01T23:59:00Z".parse().unwrap();
        assert!(card.matches_prompt(prompt.as_bytes(), now));
        for (from, to) in [
            ("first@", "second@"),
            ("1 reset", "2 resets"),
            ("04:30", "04:31"),
            ("reset 1,", "reset 2,"),
        ] {
            assert!(!card.matches_prompt(prompt.replace(from, to).as_bytes(), now));
        }
        for (now, expected) in [
            ("2030-01-02T01:00:00Z", "04:30"),
            ("2029-12-30T00:00:00Z", "Wed 04:30"),
            ("2029-12-17T00:00:00Z", "Jan 2 04:30"),
        ] {
            assert!(card.matches_prompt(
                prompt.replace("tomorrow 04:30", expected).as_bytes(),
                now.parse().unwrap()
            ));
        }
        assert!(!card.matches_prompt(prompt.as_bytes(), "2030-01-02T04:30:00Z".parse().unwrap()));
    }
}
