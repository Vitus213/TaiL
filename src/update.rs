//! Self-updater: fetches the latest `tailctl` release binary from GitHub Releases
//! (`Vitus213/TaiL`) and atomically installs it to `~/.local/bin/tailctl` (plus a
//! `tail` symlink if not shadowed), without requiring a Nix rebuild.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

const REPO: &str = "Vitus213/TaiL";
const RELEASE_API: &str = "https://api.github.com/repos/Vitus213/TaiL/releases/latest";

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
}

fn asset_name_for_host() -> Result<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Ok("tailctl-linux-x86_64"),
        ("linux", "aarch64") => Ok("tailctl-linux-aarch64"),
        (os, arch) => bail!("暂不支持的平台: {os}/{arch}"),
    }
}

fn install_dir() -> Result<PathBuf> {
    if let Ok(dir) = std::env::var("TAILCTL_INSTALL_DIR")
        && !dir.is_empty()
    {
        return Ok(PathBuf::from(dir));
    }
    let home = std::env::var("HOME").context("HOME 环境变量未设置")?;
    Ok(PathBuf::from(home).join(".local/bin"))
}

pub fn run(check_only: bool, target_tag: Option<&str>) -> Result<()> {
    let current = env!("CARGO_PKG_VERSION");
    let asset_name = asset_name_for_host()?;
    let url = match target_tag {
        Some(tag) => format!("https://api.github.com/repos/{REPO}/releases/tags/{tag}"),
        None => RELEASE_API.to_owned(),
    };

    let release: GhRelease =
        fetch_json(&url).with_context(|| format!("获取 GitHub Release 失败 ({url})"))?;
    let latest_ver = release.tag_name.trim_start_matches('v');

    println!("current  v{current}");
    println!("latest   {}", release.tag_name);

    if check_only {
        if latest_ver == current {
            println!("status   up to date");
        } else {
            println!("status   update available (run `tailctl update`)");
        }
        return Ok(());
    }

    let Some(asset) = release.assets.iter().find(|a| a.name == asset_name) else {
        bail!("Release {} 中未找到资产 `{asset_name}`", release.tag_name);
    };

    let dir = install_dir()?;
    fs::create_dir_all(&dir).with_context(|| format!("创建安装目录 {} 失败", dir.display()))?;
    let dest = dir.join("tailctl");
    let tmp = dir.join(format!(".tailctl.download.{}", std::process::id()));

    eprintln!("downloading {} ...", asset.browser_download_url);
    download_file(&asset.browser_download_url, &tmp)?;

    // Optional sha256 check if `<asset>.sha256` is present in the release.
    let sha_name = format!("{asset_name}.sha256");
    if let Some(sha_asset) = release.assets.iter().find(|a| a.name == sha_name) {
        let expected_raw = fetch_text(&sha_asset.browser_download_url)?;
        let expected = expected_raw
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        if expected.len() == 64 {
            let actual = sha256_file(&tmp)?;
            if actual != expected {
                let _ = fs::remove_file(&tmp);
                bail!("SHA256 校验失败: expected {expected}, got {actual}");
            }
            eprintln!("sha256   verified ({})", &actual[..12]);
        }
    }

    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755))?;

    // Smoke-verify downloaded binary before atomic swap.
    let ver_out = Command::new(&tmp)
        .arg("--version")
        .output()
        .context("校验新二进制失败")?;
    if !ver_out.status.success() {
        let _ = fs::remove_file(&tmp);
        bail!("下载的二进制无法执行 (--version 失败)");
    }

    fs::rename(&tmp, &dest).with_context(|| format!("替换 {} 失败", dest.display()))?;

    let installed_ver = String::from_utf8_lossy(&ver_out.stdout).trim().to_owned();
    println!("installed {} -> {}", installed_ver, dest.display());

    // Restart local `tailctl serve` if currently running so the new UI/API takes effect immediately.
    restart_local_web(&dest);
    Ok(())
}

fn fetch_json<T: serde::de::DeserializeOwned>(url: &str) -> Result<T> {
    let text = fetch_text(url)?;
    serde_json::from_str(&text).with_context(|| format!("解析 JSON 失败: {url}"))
}

fn fetch_text(url: &str) -> Result<String> {
    // Use curl so system TLS/CA/proxy settings work reliably across NixOS and standard Linux.
    let out = Command::new("curl")
        .args([
            "-fsSL",
            "-H",
            "User-Agent: tailctl-updater",
            "-H",
            "Accept: application/vnd.github+json",
            url,
        ])
        .output()
        .context("执行 curl 失败")?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        bail!("curl 请求失败: {}", err.trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn download_file(url: &str, dest: &Path) -> Result<()> {
    let status = Command::new("curl")
        .args([
            "-fSL",
            "--retry",
            "2",
            "-H",
            "User-Agent: tailctl-updater",
            "-o",
            &dest.to_string_lossy(),
            url,
        ])
        .status()
        .context("执行 curl 下载失败")?;
    if !status.success() {
        let _ = fs::remove_file(dest);
        bail!("下载失败: {url}");
    }
    Ok(())
}

fn sha256_file(path: &Path) -> Result<String> {
    let out = Command::new("sha256sum")
        .arg(path)
        .output()
        .context("执行 sha256sum 失败")?;
    if !out.status.success() {
        bail!("sha256sum 计算失败");
    }
    let text = String::from_utf8_lossy(&out.stdout);
    Ok(text
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase())
}

fn restart_local_web(bin: &Path) {
    // Stop any existing `tailctl serve` and spawn the updated binary cleanly.
    let _ = Command::new("pkill")
        .args(["-f", "tailctl serve"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    std::thread::sleep(std::time::Duration::from_millis(200));
    let _ = Command::new(bin)
        .args(["serve", "--listen", "127.0.0.1:5678"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}
