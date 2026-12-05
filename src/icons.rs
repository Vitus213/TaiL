//! XDG desktop entry & icon theme resolver for tracked Wayland app_ids.
//!
//! Resolves `app_id` (e.g. `zen`, `so.stencil.tern`, `kitty`, `wechat`, `slack`)
//! to a human-readable display name, category, and icon bytes (SVG/PNG) from
//! standard XDG directories, with in-memory caching.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::RwLock;

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct AppMeta {
    pub app_id: String,
    pub display_name: String,
    pub category: String,
    pub has_icon: bool,
}

#[derive(Debug, Clone)]
pub struct IconData {
    pub content_type: &'static str,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone)]
struct DesktopEntry {
    stem: String,
    wm_class: Option<String>,
    name: String,
    icon: Option<String>,
    categories: Vec<String>,
}

pub struct IconResolver {
    entries: Vec<DesktopEntry>,
    icon_dirs: Vec<PathBuf>,
    icon_cache: RwLock<HashMap<String, Option<IconData>>>,
}

impl IconResolver {
    pub fn new() -> Self {
        let data_dirs = xdg_data_dirs();
        let entries = scan_desktop_entries(&data_dirs);
        let icon_dirs = collect_icon_dirs(&data_dirs);
        Self {
            entries,
            icon_dirs,
            icon_cache: RwLock::new(HashMap::new()),
        }
    }

    pub fn resolve_meta(&self, app_id: &str) -> AppMeta {
        let entry = self.find_entry(app_id);
        let display_name = entry
            .map(|e| e.name.clone())
            .unwrap_or_else(|| fallback_display_name(app_id));
        let category = entry
            .and_then(|e| classify_categories(&e.categories))
            .unwrap_or_else(|| classify_app_id(app_id))
            .to_owned();
        let has_icon = self.resolve_icon(app_id).is_some();
        AppMeta {
            app_id: app_id.to_owned(),
            display_name,
            category,
            has_icon,
        }
    }

    pub fn resolve_icon(&self, app_id: &str) -> Option<IconData> {
        if let Ok(cache) = self.icon_cache.read()
            && let Some(cached) = cache.get(app_id)
        {
            return cached.clone();
        }
        let found = self.lookup_icon_uncached(app_id);
        if let Ok(mut cache) = self.icon_cache.write() {
            cache.insert(app_id.to_owned(), found.clone());
        }
        found
    }

    fn find_entry(&self, app_id: &str) -> Option<&DesktopEntry> {
        let needle = app_id.to_ascii_lowercase();
        let short = needle.rsplit('.').next().unwrap_or(&needle);

        // 1. Exact stem match (e.g. `so.stencil.tern`, `zen`, `kitty`)
        if let Some(e) = self.entries.iter().find(|e| e.stem == needle) {
            return Some(e);
        }
        // 2. Exact StartupWMClass match
        if let Some(e) = self
            .entries
            .iter()
            .find(|e| e.wm_class.as_deref() == Some(needle.as_str()))
        {
            return Some(e);
        }
        // 3. Exact display name match
        if let Some(e) = self
            .entries
            .iter()
            .find(|e| e.name.to_ascii_lowercase() == needle)
        {
            return Some(e);
        }
        // 4. Reverse-DNS suffix match (e.g. `com.mitchellh.ghostty` -> `ghostty`)
        if short != needle
            && let Some(e) = self
                .entries
                .iter()
                .find(|e| e.stem == short || e.wm_class.as_deref() == Some(short))
        {
            return Some(e);
        }
        // 5. Stem ends with `.{needle}` (e.g. `obsidian` -> `md.obsidian.obsidian`)
        let dot_suffix = format!(".{needle}");
        self.entries.iter().find(|e| e.stem.ends_with(&dot_suffix))
    }

    fn lookup_icon_uncached(&self, app_id: &str) -> Option<IconData> {
        let mut candidates = Vec::new();
        if let Some(entry) = self.find_entry(app_id)
            && let Some(icon) = &entry.icon
        {
            candidates.push(icon.clone());
        }
        let lower = app_id.to_ascii_lowercase();
        if !candidates.contains(&lower) {
            candidates.push(lower.clone());
        }
        if let Some(short) = lower.rsplit('.').next()
            && short != lower
            && !candidates.iter().any(|c| c == short)
        {
            candidates.push(short.to_owned());
        }

        for candidate in &candidates {
            let path = Path::new(candidate);
            if path.is_absolute()
                && let Some(data) = read_icon_file(path)
            {
                return Some(data);
            }
            for dir in &self.icon_dirs {
                for ext in ["svg", "png"] {
                    let p = dir.join(format!("{candidate}.{ext}"));
                    if p.is_file()
                        && let Some(data) = read_icon_file(&p)
                    {
                        return Some(data);
                    }
                }
            }
        }
        None
    }
}

fn read_icon_file(path: &Path) -> Option<IconData> {
    let bytes = fs::read(path).ok()?;
    if bytes.is_empty() || bytes.len() > 2 * 1024 * 1024 {
        return None;
    }
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase);
    let content_type = match ext.as_deref() {
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("webp") => "image/webp",
        Some("ico") => "image/x-icon",
        _ => return None,
    };
    Some(IconData {
        content_type,
        bytes,
    })
}

fn xdg_data_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(home) = std::env::var("HOME") {
        dirs.push(PathBuf::from(&home).join(".local/share"));
        dirs.push(PathBuf::from(&home).join(".nix-profile/share"));
    }
    if let Ok(user) = std::env::var("USER") {
        dirs.push(PathBuf::from(format!(
            "/etc/profiles/per-user/{user}/share"
        )));
    }
    if let Ok(raw) = std::env::var("XDG_DATA_DIRS") {
        for part in raw.split(':').filter(|s| !s.is_empty()) {
            let p = PathBuf::from(part);
            if !dirs.contains(&p) {
                dirs.push(p);
            }
        }
    }
    for fallback in [
        "/run/current-system/sw/share",
        "/usr/local/share",
        "/usr/share",
    ] {
        let p = PathBuf::from(fallback);
        if !dirs.contains(&p) {
            dirs.push(p);
        }
    }
    dirs
}

fn scan_desktop_entries(data_dirs: &[PathBuf]) -> Vec<DesktopEntry> {
    let mut entries = Vec::new();
    let mut seen_stems = HashMap::<String, ()>::new();
    for dir in data_dirs {
        let app_dir = dir.join("applications");
        let Ok(read_dir) = fs::read_dir(&app_dir) else {
            continue;
        };
        for item in read_dir.flatten() {
            let path = item.path();
            if path.extension().and_then(|s| s.to_str()) != Some("desktop") {
                continue;
            }
            let Some(stem) = path
                .file_stem()
                .and_then(|s| s.to_str())
                .map(str::to_ascii_lowercase)
            else {
                continue;
            };
            if seen_stems.contains_key(&stem) {
                continue;
            }
            if let Some(entry) = parse_desktop_file(&path, stem.clone()) {
                seen_stems.insert(stem, ());
                entries.push(entry);
            }
        }
    }
    entries
}

fn parse_desktop_file(path: &Path, stem: String) -> Option<DesktopEntry> {
    let content = fs::read_to_string(path).ok()?;
    let mut in_main = false;
    let mut name: Option<String> = None;
    let mut icon: Option<String> = None;
    let mut wm_class: Option<String> = None;
    let mut categories: Vec<String> = Vec::new();

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            in_main = line == "[Desktop Entry]";
            continue;
        }
        if !in_main {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "Name" if name.is_none() && !value.is_empty() => name = Some(value.to_owned()),
            "Icon" if icon.is_none() && !value.is_empty() => icon = Some(value.to_owned()),
            "StartupWMClass" if wm_class.is_none() && !value.is_empty() => {
                wm_class = Some(value.to_ascii_lowercase());
            }
            "Categories" => {
                categories = value
                    .split(';')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect();
            }
            _ => {}
        }
    }

    Some(DesktopEntry {
        stem,
        wm_class,
        name: name?,
        icon,
        categories,
    })
}

fn collect_icon_dirs(data_dirs: &[PathBuf]) -> Vec<PathBuf> {
    let themes = [
        "Papirus-Dark",
        "Papirus",
        "Adwaita",
        "breeze-dark",
        "hicolor",
    ];
    let subdirs = [
        "64x64/apps",
        "scalable/apps",
        "128x128/apps",
        "48x48/apps",
        "256x256/apps",
        "64x64@2x/apps",
        "32x32/apps",
        "64x64/categories",
        "scalable/categories",
        "48x48/categories",
        "64x64/devices",
        "scalable/devices",
    ];
    let mut result = Vec::new();
    for theme in themes {
        for data_dir in data_dirs {
            let theme_root = data_dir.join("icons").join(theme);
            if !theme_root.is_dir() {
                continue;
            }
            for sub in subdirs {
                let candidate = theme_root.join(sub);
                if candidate.is_dir() && !result.contains(&candidate) {
                    result.push(candidate);
                }
            }
        }
    }
    for data_dir in data_dirs {
        let pixmaps = data_dir.join("pixmaps");
        if pixmaps.is_dir() && !result.contains(&pixmaps) {
            result.push(pixmaps);
        }
    }
    result
}

fn fallback_display_name(app_id: &str) -> String {
    let short = app_id.rsplit('.').next().unwrap_or(app_id);
    let mut chars = short.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => app_id.to_owned(),
    }
}

fn classify_categories(categories: &[String]) -> Option<&'static str> {
    for cat in categories {
        match cat.as_str() {
            "Development" | "IDE" | "TerminalEmulator" | "RevisionControl" => return Some("开发"),
            "WebBrowser" => return Some("浏览"),
            "InstantMessaging" | "Chat" | "Email" | "IRCClient" => return Some("沟通"),
            "Office" | "Documentation" | "TextEditor" | "ProjectManagement" => return Some("文档"),
            "AudioVideo" | "Audio" | "Video" | "Music" | "Player" | "Graphics" => {
                return Some("影音");
            }
            "Game" => return Some("娱乐"),
            "System" | "Settings" | "Utility" => return Some("系统"),
            _ => {}
        }
    }
    None
}

fn classify_app_id(app_id: &str) -> &'static str {
    let lower = app_id.to_ascii_lowercase();
    if lower.contains("kitty")
        || lower.contains("tern")
        || lower.contains("alacritty")
        || lower.contains("wezterm")
        || lower.contains("ghostty")
        || lower.contains("zed")
        || lower.contains("code")
        || lower.contains("nvim")
        || lower.contains("cursor")
    {
        "开发"
    } else if lower.contains("zen")
        || lower.contains("firefox")
        || lower.contains("chrome")
        || lower.contains("chromium")
        || lower.contains("brave")
    {
        "浏览"
    } else if lower.contains("wechat")
        || lower.contains("slack")
        || lower.contains("feishu")
        || lower.contains("lark")
        || lower.contains("telegram")
        || lower.contains("discord")
        || lower.contains("zoom")
    {
        "沟通"
    } else if lower.contains("obsidian")
        || lower.contains("notion")
        || lower.contains("linear")
        || lower.contains("foliate")
    {
        "文档"
    } else if lower.contains("mpv") || lower.contains("obs") || lower.contains("spotify") {
        "影音"
    } else {
        "其他"
    }
}
