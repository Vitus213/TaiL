use super::*;

#[test]
fn query_preserves_encoded_separators_and_unicode() {
    let query = parse_query("app=old&app=C%2B%2B+%26+%E7%8C%AB&date=2026-12-12");
    assert_eq!(query["app"], "C++ & 猫");
    assert_eq!(query["date"], "2026-12-12");
}

#[test]
fn head_advertises_download_without_writing_data() {
    let mut bytes = Vec::new();
    Response::new("text/csv", b"a,b".as_slice())
        .send(&mut bytes, true)
        .unwrap();
    let headers = String::from_utf8(bytes).unwrap();
    assert!(headers.contains("Content-Disposition: attachment"));
    assert!(headers.contains("Content-Length: 3\r\n"));
    assert!(headers.ends_with("\r\n\r\n"));
}

#[test]
fn noctalia_web_layers() {
    let html = dashboard_html();
    assert!(!html.contains("/*NOCTALIA*/"));
    assert!(html.contains(&format!("--accent:#{:08x};", crate::noctalia::DARK.accent)));
    for feature in [
        "backdrop-filter:blur(",
        "var(--highlight)",
        "var(--shadow)",
        "var(--overlay)",
        "var(--selected)",
        "var(--radius)",
    ] {
        assert!(html.contains(feature), "missing {feature}");
    }
}

#[test]
fn noctalia_schemes_web() {
    use crate::noctalia::{SCHEME_LABELS, SCHEMES, palette};
    let html = dashboard_html();
    assert!(html.contains("id=\"scheme\"") && html.contains("id=\"mode\""));
    assert!(html.contains("localStorage.getItem") && html.contains("localStorage.setItem"));
    for (id, label) in SCHEMES.into_iter().zip(SCHEME_LABELS) {
        assert!(html.contains(&format!("<option value=\"{id}\">{label}</option>")));
        for light in [false, true] {
            let p = palette(id, light);
            let mode = if light { "light" } else { "dark" };
            let key = format!("[data-scheme={id}][data-mode={mode}]");
            let css = html.split_once(&key).unwrap().1.split('}').next().unwrap();
            assert!(css.contains(&format!("color-scheme:{mode};")));
            for (name, value) in [("accent", p.accent), ("bg", p.bg), ("ink", p.text)] {
                assert!(css.contains(&format!("--{name}:#{value:08x};")));
            }
        }
    }
    if let Some(dir) = std::env::var_os("TAIL_TEST_SCREENSHOT_DIR") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(std::path::PathBuf::from(dir).join("dashboard.html"), html).unwrap();
    }
}
