//! Persistent custom app category & daily goal store (`~/.config/tailctl/categories.json`).

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::infra::icons::IconResolver;

pub const DEFAULT_GROUPS: [&str; 6] = ["开发", "浏览", "沟通", "文档", "影音", "其他"];

fn default_goal_hours() -> f32 {
    6.0
}

fn default_scheme() -> String {
    crate::noctalia::SCHEMES[0].into()
}

fn read_scheme<'de, D: serde::Deserializer<'de>>(input: D) -> Result<String, D::Error> {
    let id = String::deserialize(input)?;
    Ok(if crate::noctalia::SCHEMES.contains(&id.as_str()) {
        id
    } else {
        default_scheme()
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CategoryConfig {
    /// Ordered list of category names (defaults to `DEFAULT_GROUPS`).
    pub groups: Vec<String>,
    /// Explicit user assignments: `app_id -> category_name`.
    #[serde(default)]
    pub assignments: BTreeMap<String, String>,
    /// Daily active target hours (default 6.0h, shown as goal line on 7d chart & topbar).
    #[serde(default = "default_goal_hours")]
    pub daily_goal_hours: f32,
    #[serde(default = "default_scheme", deserialize_with = "read_scheme")]
    pub scheme: String,
    #[serde(default)]
    pub light: bool,
}

impl Default for CategoryConfig {
    fn default() -> Self {
        Self {
            groups: DEFAULT_GROUPS.iter().map(|s| (*s).to_owned()).collect(),
            assignments: BTreeMap::new(),
            daily_goal_hours: default_goal_hours(),
            scheme: default_scheme(),
            light: false,
        }
    }
}

impl CategoryConfig {
    pub fn config_path() -> PathBuf {
        if let Ok(p) = std::env::var("TAILCTL_CATEGORIES_PATH")
            && !p.is_empty()
        {
            return PathBuf::from(p);
        }
        let base = std::env::var("XDG_CONFIG_HOME")
            .ok()
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var("HOME")
                    .ok()
                    .map(|h| PathBuf::from(h).join(".config"))
            })
            .unwrap_or_else(|| PathBuf::from("/tmp"));
        base.join("tailctl/categories.json")
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        let Ok(raw) = fs::read_to_string(&path) else {
            return Self::default();
        };
        let mut cfg: Self = serde_json::from_str(&raw).unwrap_or_default();
        if cfg.groups.is_empty() {
            cfg.groups = DEFAULT_GROUPS.iter().map(|s| (*s).to_owned()).collect();
        }
        cfg.daily_goal_hours = cfg.daily_goal_hours.clamp(1.0, 16.0);
        cfg
    }

    pub fn save(&self) -> Result<()> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension(format!("json.tmp.{}", std::process::id()));
        let bytes = serde_json::to_vec_pretty(self)?;
        fs::write(&tmp, bytes)?;
        fs::rename(&tmp, &path)?;
        Ok(())
    }

    /// Daily active target in seconds.
    pub fn daily_goal_seconds(&self) -> f64 {
        (self.daily_goal_hours.clamp(1.0, 16.0) as f64) * 3600.0
    }

    /// Cycles daily goal through practical presets: 4h -> 6h -> 8h -> 10h -> 4h.
    pub fn cycle_daily_goal(&mut self) {
        self.daily_goal_hours = match self.daily_goal_hours.round() as u32 {
            ..=4 => 6.0,
            5..=6 => 8.0,
            7..=8 => 10.0,
            _ => 4.0,
        };
    }

    /// Resolves effective category for an app: user override first, else automatic recommendation.
    pub fn category_for(&self, app_id: &str, icons: &IconResolver) -> String {
        if let Some(assigned) = self.assignments.get(app_id)
            && !assigned.is_empty()
        {
            return assigned.clone();
        }
        icons.resolve_meta(app_id).category
    }

    pub fn is_in_group(&self, app_id: &str, group: &str, icons: &IconResolver) -> bool {
        self.category_for(app_id, icons) == group
    }

    pub fn toggle_membership(&mut self, app_id: &str, group: &str, icons: &IconResolver) {
        if !self.groups.iter().any(|g| g == group) {
            self.groups.push(group.to_owned());
        }
        if self.is_in_group(app_id, group, icons) {
            if group == "其他" {
                self.assignments.remove(app_id);
            } else {
                self.assignments
                    .insert(app_id.to_owned(), "其他".to_owned());
            }
        } else {
            self.assignments.insert(app_id.to_owned(), group.to_owned());
        }
    }

    pub fn apply_recommendations<'a>(
        &mut self,
        app_ids: impl IntoIterator<Item = &'a str>,
        icons: &IconResolver,
    ) {
        for app_id in app_ids {
            let rec = icons.resolve_meta(app_id).category;
            if !self.groups.iter().any(|g| g == &rec) {
                self.groups.push(rec.clone());
            }
            self.assignments.insert(app_id.to_owned(), rec);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggle_recommend_and_goal_cycle_work() {
        let icons = IconResolver::new();
        let mut cfg = CategoryConfig::default();

        assert_eq!(cfg.category_for("zen", &icons), "浏览");
        assert!(cfg.is_in_group("zen", "浏览", &icons));

        cfg.toggle_membership("zen", "开发", &icons);
        assert_eq!(cfg.category_for("zen", &icons), "开发");

        cfg.toggle_membership("zen", "开发", &icons);
        assert_eq!(cfg.category_for("zen", &icons), "其他");

        cfg.apply_recommendations(["zen"], &icons);
        assert_eq!(cfg.category_for("zen", &icons), "浏览");

        assert_eq!(cfg.daily_goal_hours, 6.0);
        cfg.cycle_daily_goal();
        assert_eq!(cfg.daily_goal_hours, 8.0);
        cfg.cycle_daily_goal();
        assert_eq!(cfg.daily_goal_hours, 10.0);
        cfg.cycle_daily_goal();
        assert_eq!(cfg.daily_goal_hours, 4.0);
    }
}

#[test]
fn noctalia_schemes_config() {
    let legacy = r#"{"groups":["开发"],"assignments":{"test":"开发"},"daily_goal_hours":8}"#;
    let cfg: CategoryConfig = serde_json::from_str(legacy).unwrap();
    let json = serde_json::to_value(&cfg).unwrap();
    assert_eq!(json["scheme"], "default");
    assert_eq!(json["light"], false);
    for id in crate::noctalia::SCHEMES.into_iter().chain(["unknown"]) {
        let mut saved = json.clone();
        saved["scheme"] = id.into();
        saved["light"] = true.into();
        let cfg: CategoryConfig = serde_json::from_value(saved).unwrap();
        let restored = serde_json::to_value(cfg).unwrap();
        assert_eq!(
            restored["scheme"],
            if id == "unknown" { "default" } else { id }
        );
        assert_eq!(restored["light"], true);
        assert_eq!(restored["assignments"]["test"], "开发");
        assert_eq!(restored["daily_goal_hours"], 8.0);
    }
}
