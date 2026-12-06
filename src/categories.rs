//! Persistent custom app category store (`~/.config/tailctl/categories.json`).
//!
//! Combines automatic `.desktop` / heuristic recommendations with user overrides
//! toggled via checkboxes in the TaiL GUI.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::icons::IconResolver;

pub const DEFAULT_GROUPS: [&str; 6] = ["开发", "浏览", "沟通", "文档", "影音", "其他"];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CategoryConfig {
    /// Ordered list of category names (defaults to `DEFAULT_GROUPS`).
    pub groups: Vec<String>,
    /// Explicit user assignments: `app_id -> category_name`.
    #[serde(default)]
    pub assignments: BTreeMap<String, String>,
}

impl Default for CategoryConfig {
    fn default() -> Self {
        Self {
            groups: DEFAULT_GROUPS.iter().map(|s| (*s).to_owned()).collect(),
            assignments: BTreeMap::new(),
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

    /// Resolves effective category for an app: user override first, else automatic recommendation.
    pub fn category_for(&self, app_id: &str, icons: &IconResolver) -> String {
        if let Some(assigned) = self.assignments.get(app_id)
            && !assigned.is_empty()
        {
            return assigned.clone();
        }
        icons.resolve_meta(app_id).category
    }

    /// Returns true if `app_id` currently belongs to `group` (either via user assignment or recommendation).
    pub fn is_in_group(&self, app_id: &str, group: &str, icons: &IconResolver) -> bool {
        self.category_for(app_id, icons) == group
    }

    /// Toggles membership of `app_id` in `group`:
    /// - If currently in `group`, moves to `"其他"` (or unassigns if `group == "其他"`).
    /// - Otherwise explicitly assigns `app_id -> group`.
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

    /// Applies automatic recommendations for all provided apps (filling assignments explicitly).
    pub fn apply_recommendations(&mut self, app_ids: &[String], icons: &IconResolver) {
        for app_id in app_ids {
            let rec = icons.resolve_meta(app_id).category;
            if !self.groups.iter().any(|g| g == &rec) {
                self.groups.push(rec.clone());
            }
            self.assignments.insert(app_id.clone(), rec);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggle_and_recommend_categories_persist_cleanly() {
        let icons = IconResolver::new();
        let mut cfg = CategoryConfig::default();

        // Default recommendation for zen is 浏览
        assert_eq!(cfg.category_for("zen", &icons), "浏览");
        assert!(cfg.is_in_group("zen", "浏览", &icons));

        // Toggle zen into 开发
        cfg.toggle_membership("zen", "开发", &icons);
        assert_eq!(cfg.category_for("zen", &icons), "开发");
        assert!(cfg.is_in_group("zen", "开发", &icons));

        // Toggle zen off 开发 -> moves to 其他
        cfg.toggle_membership("zen", "开发", &icons);
        assert_eq!(cfg.category_for("zen", &icons), "其他");

        // Re-apply recommendations restores 浏览
        cfg.apply_recommendations(&["zen".to_owned()], &icons);
        assert_eq!(cfg.category_for("zen", &icons), "浏览");
    }
}
