"""Build TaiL, then launch the two capture suites with private data and displays."""

import importlib.util
import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import traceback
from datetime import datetime, timezone
from http.server import ThreadingHTTPServer
from pathlib import Path

sys.dont_write_bytecode = True
from fixture import HOST, ActivityWatch

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]


def fresh(out):
    if out.is_symlink() or any(out.iterdir()):
        raise ValueError(f"拒绝使用非空目录或链接 {out}")


def isolated(home):
    env = {
        key: os.environ[key]
        for key in ("PATH", "FONTCONFIG_FILE", "LANG", "LD_LIBRARY_PATH")
        if key in os.environ
    }
    env.update(
        HOME=str(home),
        # Keep all 130 minutes of activity within today, even near midnight.
        # POSIX TZ offsets are hours west of UTC.
        TZ=f"UTC{datetime.now(timezone.utc).hour - 12:+}",
        TAILCTL_MAGPIE_DISABLE="1",
        TAILCTL_CATEGORIES_PATH=str(home / "categories.json"),
        WLR_BACKENDS="headless",
        WLR_RENDERER="pixman",
        XDG_SESSION_TYPE="wayland",
    )
    for key in ("RUNTIME_DIR", "CONFIG_HOME", "CACHE_HOME", "DATA_HOME", "STATE_HOME"):
        path = home / key
        path.mkdir(mode=0o700)
        env["XDG_" + key] = str(path)
    return env


def chromium():
    return (
        os.getenv("PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH")
        or shutil.which("chromium")
        or shutil.which("google-chrome")
    )


def run_suite(name, out, aw, home):
    env = isolated(home)
    env.update(
        VISUAL_OUT=str(out),
        VISUAL_AW=f"http://127.0.0.1:{aw.server_port}",
        VISUAL_HOST=HOST,
        VISUAL_BIN=str(ROOT / "target/release"),
        VISUAL_PYTHON=sys.executable,
        VISUAL_SCRIPT=str(HERE / "capture.py"),
    )
    if name == "native":
        subprocess.run(
            [
                "cargo",
                "build",
                "--release",
                "--locked",
                "--target-dir",
                "target",
                "--manifest-path",
                HERE / "pointer/Cargo.toml",
            ],
            check=True,
            timeout=300,
        )
        config = home / "sway.conf"
        config.write_text(
            "xwayland disable\noutput * mode 1600x1000\n"
            'for_window [app_id="tail-dashboard"] floating enable, border none, move position 0 0\n'
            'exec "$VISUAL_PYTHON" -B "$VISUAL_SCRIPT" native\n'
        )
        cmd = ["dbus-run-session", "--", "sway", "-c", config]
    else:
        if not chromium():
            raise FileNotFoundError("Chromium")
        env["VISUAL_CHROMIUM"] = chromium()
        cmd = [sys.executable, "-B", HERE / "capture.py", "web"]
    before = aw.summaries
    with subprocess.Popen(cmd, env=env, start_new_session=True) as proc:
        try:
            status = proc.wait(timeout=90)
        finally:
            try:
                os.killpg(proc.pid, signal.SIGTERM)
            except ProcessLookupError:
                pass
    if status or not (home / "completed").exists() or aw.summaries == before:
        raise RuntimeError(f"{name} 未完成，退出码 {status}，合成数据查询 {aw.summaries - before}")


def main(out):
    fresh(out)
    missing = (
        not chromium()
        or not all(shutil.which(c) for c in ("sway", "swaymsg", "grim"))
        or not all(importlib.util.find_spec(m) for m in ("PIL", "playwright"))
    )
    if missing and shutil.which("nix") and "--inside" not in sys.argv:
        status = subprocess.call(
            [
                "nix",
                "shell",
                "--impure",
                "--file",
                HERE / "env.nix",
                "--command",
                "python3",
                "-B",
                HERE / "check.py",
                out,
                "--inside",
            ]
        )
        if (out / "results.json").exists():
            return status
        raise RuntimeError(f"Nix 验收环境启动失败，退出码 {status}")
    subprocess.run(
        ["cargo", "build", "--release", "--locked", "--target-dir", "target", "--bin", "tailctl"],
        check=True,
        timeout=600,
    )
    checks = []
    with ThreadingHTTPServer(("127.0.0.1", 0), ActivityWatch) as aw:
        aw.summaries = 0
        threading.Thread(target=aw.serve_forever, daemon=True).start()
        try:
            for name in ("native", "web"):
                start = len(checks)
                try:
                    with tempfile.TemporaryDirectory() as home:
                        run_suite(name, out, aw, Path(home))
                except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as error:
                    traceback.print_exc()
                    checks.append(
                        {"suite": name, "name": "启动与执行", "ok": False, "detail": str(error)}
                    )
                rows = out / f"{name}.jsonl"
                if rows.exists():
                    checks.extend(json.loads(line) for line in rows.read_text().splitlines())
                if not any(
                    row.get("image") and (out / row["image"]).is_file() for row in checks[start:]
                ):
                    checks.append(
                        {"suite": name, "name": "截图", "ok": False, "detail": "缺少截图"}
                    )
        finally:
            aw.shutdown()
    return finish(out, checks)


def finish(out, checks):
    ok = bool(checks) and all(row["ok"] for row in checks)
    (out / "results.json").write_text(
        json.dumps({"ok": ok, "checks": checks}, ensure_ascii=False, indent=2)
    )
    return int(not ok)


if __name__ == "__main__":
    target = Path(sys.argv[1]).absolute()
    fresh(target)
    os.chdir(ROOT)
    try:
        sys.exit(main(target))
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as error:
        traceback.print_exc()
        sys.exit(
            finish(
                target,
                [
                    {"suite": s, "name": "构建环境", "ok": False, "detail": str(error)}
                    for s in ("native", "web")
                ],
            )
        )
