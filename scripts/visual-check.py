"""Collect fresh visual checks and build an offline, relocatable report."""

import argparse
import json
import subprocess
import sys
import tempfile
import time
from datetime import datetime
from html import escape
from pathlib import Path
from urllib.parse import quote

ROOT = Path(__file__).resolve().parents[1]
SUITES = {"tail": ("native", "web"), "voiceless": ("gpui", "web", "tauri", "eww")}


REQUIRED = {
    "native": {
        "overview",
        "apps",
        "pages",
        "tokens",
        "timeline",
        "manage",
        "quota",
        "calendar",
        "compact",
        "compact-calendar",
        "picker",
        "lagoon",
        "reloaded",
    },
    "web": {
        f"{view}-{width}"
        for width in (1220, 375)
        for view in ("overview", "apps", "pages", "tokens", "timeline")
    }
    | {"lagoon-reloaded"},
}


def new_run(destination):
    if destination:
        out = Path(destination).absolute()
        out.mkdir(parents=True, exist_ok=True)
        if out.is_symlink() or any(out.iterdir()):
            raise SystemExit(f"拒绝复用已有结果或链接目录 {out}")
    else:
        parent = ROOT / "target/visual-check"
        parent.mkdir(parents=True, exist_ok=True)
        out = Path(
            tempfile.mkdtemp(
                prefix=datetime.now().strftime("%Y%m%d-%H%M%S-"), dir=parent
            )
        )
    print("报告目录", out, flush=True)
    return out


def execute(command, cwd, log):
    print("执行", *command, flush=True)
    with log.open("w") as stream:
        try:
            status = subprocess.run(
                command, cwd=cwd, stdout=stream, stderr=subprocess.STDOUT, check=False
            ).returncode
        except OSError as error:
            print(error, file=stream)
            return str(error)
    return f"退出码 {status}" if status else ""


def screenshot(folder, name, start):
    if (
        not isinstance(name, str)
        or Path(name).is_absolute()
        or ".." in Path(name).parts
    ):
        raise ValueError(f"需要相对路径 {name}")
    path = folder / name
    if (
        not name.lower().endswith(".png")
        or not path.resolve().is_relative_to(folder.resolve())
        or path.is_symlink()
        or not path.is_file()
        or path.stat().st_mtime_ns < start
    ):
        raise ValueError(f"缺图、旧图或引用越界 {name}")
    with path.open("rb") as stream:
        if stream.read(8) != b"\x89PNG\r\n\x1a\n":
            raise ValueError(f"无效 PNG {name}")
    # Decode actual pixels. Distinct colors alone cannot rule out an empty app,
    # so each capture suite also checks its own content and interactions.
    result = subprocess.run(
        [
            "magick",
            "-regard-warnings",
            str(path),
            "-alpha",
            "remove",
            "-format",
            "%m %w %h %k",
            "info:",
        ],
        capture_output=True,
        text=True,
        timeout=30,
        check=False,
    )
    if result.returncode or not result.stdout.startswith("PNG "):
        raise ValueError(f"无法解码 {name} {result.stderr[:300]}")
    _, width, height, colors = result.stdout.split()
    if min(int(width), int(height)) < 2 or int(colors) < 2:
        raise ValueError(f"空白截图 {name}")
    return f"{width}×{height}"


def tail_run(out, start):
    folder = out / "tail"
    folder.mkdir()
    error = execute(
        [sys.executable, "scripts/visual-tail/check.py", folder], ROOT, out / "tail.log"
    )
    rows = []
    try:
        data = json.loads((folder / "results.json").read_text())
        rows = data["checks"]
        if not isinstance(rows, list) or not all(isinstance(c, dict) for c in rows):
            raise ValueError("无效的 checks")
        if data.get("ok", True) is not True or any(
            c.get("suite") not in SUITES["tail"] for c in rows
        ):
            error += " 检查器报告失败或存在未知分组"
    except (OSError, ValueError, KeyError, TypeError) as exc:
        rows = []
        error += f" 读取结果失败 {exc}"
    # Attribute an expected nonzero exit to its failing suite. Without an
    # explicit failing check the child failure applies to the whole run.
    attributed = any(
        row.get("ok") is False and row.get("suite") in SUITES["tail"] for row in rows
    )
    for suite in SUITES["tail"]:
        images, details = [], []
        ok = not error or attributed
        for row in rows:
            if row.get("suite") != suite:
                continue
            passed = row.get("ok") is True and bool(row.get("name"))
            ok &= passed
            details.append(
                f"{'✓' if passed else '✗'} {row.get('name')}　{row.get('detail', '')}"
            )
            if image := row.get("image"):
                try:
                    size = screenshot(folder, image, start)
                    details[-1] += f"　{size}"
                    images.append(f"tail/{image}")
                except (
                    OSError,
                    TypeError,
                    ValueError,
                    subprocess.TimeoutExpired,
                ) as exc:
                    ok = False
                    details.append(str(exc))
        missing = sorted(
            name for name in REQUIRED[suite] if f"tail/{suite}-{name}.png" not in images
        )
        if missing:
            details.append("缺少场景 " + ", ".join(missing))
            ok = False
        if error and not ok:
            details.append(error)
        yield {
            "name": suite,
            "ok": ok and bool(images),
            "detail": "\n".join(details),
            "images": list(dict.fromkeys(images)),
            "log": "tail.log",
        }


def both_repos(out, peer):
    for name, repo in [("tail", ROOT), ("voiceless", peer)]:
        folder, log = out / name, out / f"{name}.log"
        start = time.time_ns()
        error = execute(["just", "visual-check", folder], repo, log)
        report = folder / "index.html"
        images, details = [], []
        try:
            data = json.loads((folder / "result.json").read_text())
            checks = data["checks"]
            if (
                data["ok"] is not True
                or not report.is_file()
                or not report.stat().st_size
            ):
                error += " 子报告失败或缺失"
            if len(checks) != len(SUITES[name]) or {c["name"] for c in checks} != set(
                SUITES[name]
            ):
                error += " 检查分组不完整"
            for row in checks:
                passed = row["ok"] is True and bool(row["images"])
                if not passed:
                    error += f" {row['name']} 失败或缺图"
                for image in row["images"]:
                    screenshot(folder, image, start)
                    images.append(f"{name}/{image}")
                details.append(
                    f"{'✓' if passed else '✗'} {row['name']}　{len(row['images'])} 张"
                )
        except (
            OSError,
            ValueError,
            KeyError,
            TypeError,
            subprocess.TimeoutExpired,
        ) as exc:
            error += f" 证据校验失败 {exc}"
        if error:
            details.append(error)
        yield {
            "name": name,
            "ok": not error,
            "detail": "\n".join(details),
            "images": images,
            "report": f"{name}/index.html" if report.is_file() else "",
            "log": log.name,
        }


def publish(out, checks):
    ok = all(c["ok"] for c in checks) and bool(checks)
    result = json.dumps({"ok": ok, "checks": checks}, ensure_ascii=False, indent=2)
    (out / "result.json").write_text(result + "\n")
    status = "通过" if ok else "失败"
    html = [
        """<!doctype html><html lang="zh-CN"><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1"><title>应用截图验收</title>
<style>body{max-width:1100px;margin:auto;padding:24px;background:#131320;color:#f6f3ff;font:16px/1.7 system-ui}
a{color:#c4b5fd}section{background:#29283f;padding:20px;margin:20px 0;border-radius:20px}
.ok{color:#87e3ca}.fail{color:#ff9b99}pre{white-space:pre-wrap;overflow-wrap:anywhere}
div{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(300px,100%),1fr));gap:16px}
img{display:block;max-width:100%;max-height:420px;margin:auto}div a{overflow-wrap:anywhere}</style>""",
        f'<h1>应用截图验收 · {status}</h1>{datetime.now():%F %T}　<a href="result.json">JSON</a>',
    ]
    for row in checks:
        label, style = ("通过", "ok") if row["ok"] else ("失败", "fail")
        print(
            row["name"], label, row["detail"] if not row["ok"] else len(row["images"])
        )
        html.append(
            f'<section><h2 class="{style}">{escape(row["name"])} · {label}</h2>'
        )
        for key, text in [("report", "详细报告"), ("log", "日志")]:
            if row.get(key):
                html.append(f'<a href="{quote(row[key])}">{text}</a>　')
        html.append(f"<pre>{escape(row['detail'])}</pre><div>")
        for image in row["images"]:
            url = quote(image)
            html.append(
                f'<a href="{url}"><img loading="lazy" src="{url}">{escape(image)}</a>'
            )
        html.append("</div></section>")
    report = out / "index.html"
    report.write_text("\n".join(html) + "</html>\n")
    print(report.as_uri())
    return 0 if ok else 1


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("destination", nargs="?")
    parser.add_argument("--all", type=Path, metavar="VOICELESS")
    args = parser.parse_args()
    directory = new_run(args.destination)
    rows = (
        both_repos(directory, args.all)
        if args.all
        else tail_run(directory, time.time_ns())
    )
    sys.exit(publish(directory, list(rows)))
