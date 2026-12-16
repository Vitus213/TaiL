#[path = "../src/noctalia.rs"]
mod noctalia;
use noctalia::{SCHEMES, palette};
use std::{fs, process::Command};

#[test]
fn cross_repo_check_rejects_palette_drift() {
    let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("noctalia");
    let check = || {
        Command::new("bash")
            .arg("scripts/check-noctalia.sh")
            .arg(&root)
            .output()
            .unwrap()
            .status
            .success()
    };
    for path in [
        "frontend/src/style.css",
        "desktop/ui/index.html",
        "contrib/eww-overlay/eww.scss",
        "contrib/eww-overlay/eww.yuck",
    ] {
        let file = root.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, "#131320 #C4B5FD #f4f3fb #6346b4").unwrap();
    }
    let css = root.join("frontend/src/style.css");
    let overlay = root.join("contrib/eww-overlay/voiceless-overlay.py");
    let mut styles = fs::read_to_string(&css).unwrap();
    let mut table = String::from("PALETTES = {\n");
    for id in SCHEMES {
        table.push_str(&format!("'{id}': ("));
        for mode in ["dark", "light"] {
            let p = palette(id, mode == "light");
            let [bg, card, text, accent] =
                [p.bg, p.card, p.text, p.accent].map(|v| format!("{:06x}", v >> 8));
            styles.push_str(&format!(r#":root[data-scheme="{id}"][data-theme="{mode}"] {{ --panel: #{bg}; --surface: #{card}; --ink: #{text}; --sig: #{accent}; }}"#));
            table.push_str(&format!("('{bg}', '#{text}', '#{accent}'),"));
        }
        table.push_str("),\n");
    }
    table.push('}');
    fs::write(&overlay, &table).unwrap();
    fs::write(&css, &styles).unwrap();
    let copy = root.join("voiceless-ui/src/noctalia.rs");
    fs::create_dir_all(copy.parent().unwrap()).unwrap();
    fs::write(&copy, "stale").unwrap();
    assert!(!check());
    fs::copy("src/noctalia.rs", &copy).unwrap();
    assert!(check());
    fs::write(&overlay, table.replace("#146342", "#146343")).unwrap();
    assert!(!check());
    fs::write(&overlay, &table).unwrap();
    fs::write(&css, styles.replace("#69dfed", "#69dfee")).unwrap();
    assert!(!check());
    fs::write(&css, styles.replace("#6346b4", "#6346b5")).unwrap();
    assert!(!check());
    fs::write(css, styles).unwrap();
    fs::write(root.join("contrib/eww-overlay/eww.yuck"), "#c4b5fe").unwrap();
    assert!(!check());
}
