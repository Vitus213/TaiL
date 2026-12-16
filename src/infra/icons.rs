//! XDG desktop entry & icon theme resolver with O(1) indexed lookup & metadata caching.
//!
//! Avoids storing duplicate raw SVG/PNG byte buffers in RAM: resolves file paths once
//! and reads bytes on demand for callers (web `/api/icon/` or GUI decoded `Pixmap` cache).

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::RwLock;

use crate::domain::AppMeta;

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
    category: Option<&'static str>,
}

pub struct IconResolver {
    entries: Vec<DesktopEntry>,
    by_stem: HashMap<String, usize>,
    by_wm_class: HashMap<String, usize>,
    icon_dirs: Vec<PathBuf>,
    cache: RwLock<HashMap<String, ResolvedApp>>,
}

struct ResolvedApp {
    entry: Option<usize>,
    path: Option<PathBuf>,
}

impl Default for IconResolver {
    fn default() -> Self {
        Self::new()
    }
}

impl IconResolver {
    pub fn new() -> Self {
        let data_dirs = xdg_data_dirs();
        Self::from_entries(
            scan_desktop_entries(&data_dirs),
            collect_icon_dirs(&data_dirs),
        )
    }

    fn from_entries(entries: Vec<DesktopEntry>, icon_dirs: Vec<PathBuf>) -> Self {
        let mut by_stem = HashMap::with_capacity(entries.len());
        let mut by_wm_class = HashMap::new();
        for (i, e) in entries.iter().enumerate() {
            by_stem.entry(e.stem.clone()).or_insert(i);
            if let Some(wm) = &e.wm_class {
                by_wm_class.entry(wm.clone()).or_insert(i);
            }
        }
        Self {
            entries,
            by_stem,
            by_wm_class,
            icon_dirs,
            cache: RwLock::default(),
        }
    }

    pub fn resolve_meta(&self, app_id: &str) -> AppMeta {
        let (index, has_icon) = self.resolve(app_id, |app| (app.entry, app.path.is_some()));
        let entry = index.map(|i| &self.entries[i]);
        AppMeta {
            app_id: app_id.to_owned(),
            display_name: entry
                .map(|e| e.name.clone())
                .unwrap_or_else(|| fallback_display_name(app_id)),
            category: entry
                .and_then(|e| e.category)
                .unwrap_or_else(|| classify_app_id(app_id))
                .to_owned(),
            has_icon,
        }
    }

    pub fn resolve_icon(&self, app_id: &str) -> Option<IconData> {
        let path = self.resolve(app_id, |app| app.path.clone())?;
        read_icon_file(&path)
    }

    fn resolve<T>(&self, app_id: &str, select: impl FnOnce(&ResolvedApp) -> T) -> T {
        if let Ok(cache) = self.cache.read()
            && let Some(app) = cache.get(app_id)
        {
            return select(app);
        }
        let lower = app_id.to_ascii_lowercase();
        let entry = self.find_entry(&lower);
        let icon = entry.and_then(|i| self.entries[i].icon.as_deref());
        let app = ResolvedApp {
            entry,
            path: self.lookup_icon(&lower, icon),
        };
        let result = select(&app);
        if let Ok(mut cache) = self.cache.write() {
            if cache.len() >= 512 {
                cache.clear();
            }
            cache.insert(app_id.to_owned(), app);
        }
        result
    }

    fn find_entry(&self, needle: &str) -> Option<usize> {
        self.by_stem
            .get(needle)
            .or_else(|| self.by_wm_class.get(needle))
            .copied()
            .or_else(|| {
                self.entries
                    .iter()
                    .position(|e| e.name.eq_ignore_ascii_case(needle))
            })
            .or_else(|| {
                let (_, short) = needle.rsplit_once('.')?;
                self.by_stem
                    .get(short)
                    .into_iter()
                    .chain(self.by_wm_class.get(short))
                    .min()
                    .copied()
            })
            .or_else(|| {
                self.entries.iter().position(|e| {
                    e.stem
                        .strip_suffix(needle)
                        .is_some_and(|prefix| prefix.ends_with('.'))
                })
            })
    }

    fn lookup_icon(&self, lower: &str, icon: Option<&str>) -> Option<PathBuf> {
        if let Some(path) = icon
            .map(Path::new)
            .filter(|p| p.is_absolute() && usable_icon(p))
        {
            return Some(path.to_owned());
        }
        let short = lower.rsplit_once('.').map(|(_, s)| s);
        for candidate in [
            icon,
            (icon != Some(lower)).then_some(lower),
            short.filter(|_| short != icon),
        ]
        .into_iter()
        .flatten()
        {
            if candidate.contains('/') {
                continue;
            }
            let names = [format!("{candidate}.svg"), format!("{candidate}.png")];
            for dir in &self.icon_dirs {
                for name in &names {
                    let p = dir.join(name);
                    if usable_icon(&p) {
                        return Some(p);
                    }
                }
            }
        }
        None
    }
}

#[test]
fn specific_desktop_categories_override_generic_tags() {
    assert_eq!(
        classify_categories("Utility;TextEditor;Development;IDE;"),
        Some("开发")
    );
    assert_eq!(
        classify_categories("System;TerminalEmulator;"),
        Some("开发")
    );
    assert_eq!(classify_categories("Utility;WebBrowser;"), Some("浏览"));
    assert_eq!(classify_categories("Settings;Utility;"), Some("系统"));
}

#[test]
fn exact_display_name_precedes_short_stem() {
    let entry = |stem: &str, name: &str| DesktopEntry {
        stem: stem.into(),
        wm_class: None,
        name: name.into(),
        icon: None,
        category: None,
    };
    let resolver = IconResolver::from_entries(
        vec![entry("editor", "Other"), entry("full", "Org.Editor")],
        Vec::new(),
    );
    assert_eq!(
        resolver.resolve_meta("org.editor").display_name,
        "Org.Editor"
    );
}

const MAX_ICON_BYTES: u64 = 2 * 1024 * 1024;

fn usable_icon(path: &Path) -> bool {
    path.metadata()
        .is_ok_and(|m| m.is_file() && (1..=MAX_ICON_BYTES).contains(&m.len()))
        && icon_type(path).is_some()
        && fs::File::open(path).is_ok()
}

fn icon_type(path: &Path) -> Option<&'static str> {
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
    Some(content_type)
}

fn read_icon_file(path: &Path) -> Option<IconData> {
    let content_type = icon_type(path)?;
    let bytes = fs::read(path).ok()?;
    (1..=MAX_ICON_BYTES)
        .contains(&(bytes.len() as u64))
        .then_some(IconData {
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
        let Ok(read_dir) = fs::read_dir(dir.join("applications")) else {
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
    let mut category = None;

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
                category = classify_categories(value);
            }
            _ => {}
        }
    }

    Some(DesktopEntry {
        stem,
        wm_class,
        name: name?,
        icon,
        category,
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

fn classify_categories(categories: &str) -> Option<&'static str> {
    // Desktop entries often list Utility or TextEditor before a more precise role.
    let mut fallback = None;
    for cat in categories.split(';') {
        match cat.trim() {
            "Development" | "IDE" | "TerminalEmulator" | "RevisionControl" => return Some("开发"),
            "WebBrowser" => return Some("浏览"),
            "InstantMessaging" | "Chat" | "Email" | "IRCClient" => return Some("沟通"),
            "Office" | "Documentation" | "TextEditor" | "ProjectManagement" => {
                fallback = Some("文档")
            }
            "AudioVideo" | "Audio" | "Video" | "Music" | "Player" | "Graphics" => {
                return Some("影音");
            }
            "Game" => return Some("娱乐"),
            "System" | "Settings" | "Utility" if fallback.is_none() => fallback = Some("系统"),
            _ => {}
        }
    }
    fallback
}

fn classify_app_id(app_id: &str) -> &'static str {
    let lower = app_id.to_ascii_lowercase();
    if [
        "kitty",
        "tern",
        "alacritty",
        "wezterm",
        "ghostty",
        "zed",
        "code",
        "nvim",
        "cursor",
    ]
    .iter()
    .any(|k| lower.contains(k))
    {
        "开发"
    } else if ["zen", "firefox", "chrome", "chromium", "brave"]
        .iter()
        .any(|k| lower.contains(k))
    {
        "浏览"
    } else if [
        "wechat", "slack", "feishu", "lark", "telegram", "discord", "zoom",
    ]
    .iter()
    .any(|k| lower.contains(k))
    {
        "沟通"
    } else if ["obsidian", "notion", "linear", "foliate"]
        .iter()
        .any(|k| lower.contains(k))
    {
        "文档"
    } else if ["mpv", "obs", "spotify"].iter().any(|k| lower.contains(k)) {
        "影音"
    } else {
        "其他"
    }
}
