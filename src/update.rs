//! Self-updater: resolves the latest `tailctl` tag from GitHub Releases
//! via HTTP redirect (`https://github.com/Vitus213/TaiL/releases/latest`, avoiding
//! GitHub REST API rate limits), downloads the release binary + `.sha256`,
//! verifies SHA256 and `--version`, atomically installs to `~/.local/bin/tailctl`,
//! and restarts `tailctl serve`.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};

const REPO: &str = "Vitus213/TaiL";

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

fn resolve_latest_tag() -> Result<String> {
    // Follow the public releases/latest redirect -> .../releases/tag/vX.Y.Z
    // (does not consume GitHub REST API rate limit).
    let latest_url = format!("https://github.com/{REPO}/releases/latest");
    let out = Command::new("curl")
        .args([
            "-fsSLI",
            "-o",
            "/dev/null",
            "-w",
            "%{url_effective}",
            "-H",
            "User-Agent: tailctl-updater",
            &latest_url,
        ])
        .output()
        .context("执行 curl 解析最新 tag 失败")?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        bail!("解析最新版本失败: {}", err.trim());
    }
    let effective = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    let tag = effective
        .rsplit_once("/tag/")
        .map(|(_, t)| t.trim_end_matches('/').to_owned())
        .filter(|t| !t.is_empty())
        .with_context(|| format!("无法从跳转 URL 解析 tag: {effective}"))?;
    Ok(tag)
}

pub fn run(check_only: bool, target_tag: Option<&str>) -> Result<()> {
    let current = env!("CARGO_PKG_VERSION");
    let asset_name = asset_name_for_host()?;
    let tag = match target_tag {
        Some(t) => t.to_owned(),
        None => resolve_latest_tag()?,
    };
    let latest_ver = tag.trim_start_matches('v');

    println!("current  v{current}");
    println!("latest   {tag}");

    if check_only {
        if latest_ver == current {
            println!("status   up to date");
        } else {
            println!("status   update available (run `tailctl update`)");
        }
        return Ok(());
    }

    let base_url = format!("https://github.com/{REPO}/releases/download/{tag}");
    let bin_url = format!("{base_url}/{asset_name}");
    let sha_url = format!("{base_url}/{asset_name}.sha256");

    let dir = install_dir()?;
    fs::create_dir_all(&dir).with_context(|| format!("创建安装目录 {} 失败", dir.display()))?;
    let dest = dir.join("tailctl");
    let tmp = dir.join(format!(".tailctl.download.{}", std::process::id()));

    eprintln!("downloading {bin_url} ...");
    download_file(&bin_url, &tmp)?;

    // Verify SHA256 if `.sha256` asset is available.
    if let Ok(expected_raw) = fetch_text(&sha_url) {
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

    restart_local_web(&dest);
    Ok(())
}

fn fetch_text(url: &str) -> Result<String> {
    let out = Command::new("curl")
        .args(["-fsSL", "-H", "User-Agent: tailctl-updater", url])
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
