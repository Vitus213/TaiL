"""Runs only under the private Sway session or with a fresh browser profile."""

import json
import os
import re
import subprocess
import sys
import time
from contextlib import contextmanager
from pathlib import Path

from PIL import Image
from pixels import content, donut, overlay, require

SUITE = sys.argv[1]
OUT = Path(os.environ["VISUAL_OUT"])
BIN = Path(os.environ["VISUAL_BIN"])
SIZE = (1220, 800)
COMPACT = (860, 560)


def record(name, detail, path, ok=True):
    row = {"suite": SUITE, "name": name, "detail": detail, "image": path.name, "ok": ok}
    with (OUT / f"{SUITE}.jsonl").open("a") as output:
        print(json.dumps(row, ensure_ascii=False), file=output)


@contextmanager
def child(*command, **kwargs):
    with subprocess.Popen(command, **kwargs) as proc:
        try:
            yield proc
        finally:
            if proc.poll() is None:
                proc.terminate()
                proc.wait(timeout=5)


def app(mode, *args, **kwargs):
    return child(
        BIN / "tailctl",
        mode,
        "--host",
        os.environ["VISUAL_HOST"],
        "--server",
        os.environ["VISUAL_AW"],
        *args,
        **kwargs,
    )


def sway(*args):
    return subprocess.check_output(["swaymsg", "-r", *args], timeout=5)


def render_barrier():
    # Let Sway deliver separate pointer actions across repaint cycles.
    for _ in range(6):
        subprocess.run(
            ["grim", "-g", "0,0 1x1", "-"], stdout=subprocess.DEVNULL, timeout=5, check=True
        )


def click(x, y):
    sway(
        f"seat seat0 cursor set {x} {y}; seat seat0 cursor press button1; seat seat0 cursor release button1"
    )
    render_barrier()


def window(node):
    if node.get("app_id") == "tail-dashboard":
        return node["rect"]
    for item in node["nodes"] + node["floating_nodes"]:
        found = window(item)
        if found:
            return found


def native_shot(name, size=SIZE, *, tab=None, panel=None, light=False):
    path = OUT / f"native-{name}.png"
    width, height = size
    deadline = time.monotonic() + 10
    previous = None
    changed = time.monotonic()
    problem = "窗口尚未就绪"
    while time.monotonic() < deadline:
        rect = window(json.loads(sway("-t", "get_tree")))
        if rect != {"x": 0, "y": 0, "width": width, "height": height}:
            problem = f"实际窗口 {rect}，预期 (0,0) {size}"
            continue
        subprocess.run(["grim", "-g", f"0,0 {width}x{height}", path], check=True, timeout=5)
        with Image.open(path) as png:
            frame = png.convert("RGB")
        # Require two identical consecutive rendered frames, as well as the
        # new state. A pair of old frames during an async load is insufficient.
        pixels = frame.tobytes()
        prior, previous = previous, pixels
        if prior != pixels:
            changed = time.monotonic()
            continue
        if time.monotonic() - changed < 0.45:
            continue
        try:
            ink = content(frame, size, light)
            detail = f"正文前景像素 {ink}"
            if name == "tokens":
                message = frame.crop((550, 420, 750, 475)).convert("L")
                require(sum(message.histogram()[145:]) >= 100, "缺少居中的 Magpie 已禁用提示")
            if panel is not None:
                detail += "，" + overlay(frame, panel)
                if name == "picker":
                    colors = [frame.getpixel((554, 183 + 44 * i)) for i in range(5)]
                    require(
                        colors
                        == [
                            (196, 181, 253),
                            (95, 211, 156),
                            (255, 141, 178),
                            (105, 223, 237),
                            (245, 181, 74),
                        ],
                        f"配色样本 {colors}",
                    )
            else:
                bg = frame.getpixel((width - 1, height - 1))
                require(bg == ((228, 246, 248) if light else (19, 19, 32)), f"底色 {bg}")
                detail += f"，底色 {bg}"
                if tab is not None:
                    y = 88 + 64 * tab
                    icon = frame.crop((38, y + 6, 66, y + 30))
                    active = sum(c == (196, 181, 253) for c in icon.getdata())
                    require(active > 5, f"导航 {tab + 1} 未选中，强调色像素 {active}")
                    detail += f"，导航 {tab + 1} 选中"
                if name in ("overview", "compact", "lagoon", "reloaded"):
                    require(ink > 2500, f"概览数据未显示，像素 {ink}")
                    detail += "，" + donut(frame)
            record(name, detail, path)
            return
        except ValueError as error:
            problem = str(error)
    record(name, problem, path, False)
    raise RuntimeError(problem)


def native():
    require(
        os.environ["WLR_BACKENDS"] == "headless"
        and os.environ["SWAYSOCK"].startswith(os.environ["XDG_RUNTIME_DIR"] + "/"),
        "非隔离桌面",
    )
    with child(BIN / "test-pointer", stdin=subprocess.PIPE, stdout=subprocess.PIPE) as pointer:
        require(pointer.stdout.readline().strip() == b"connected", "无法创建设备")
        with app("gui") as gui:
            for i, name in enumerate(
                ("overview", "apps", "pages", "tokens", "timeline", "manage", "quota")
            ):
                if i:
                    click(52, 116 + i * 64)
                native_shot(name, tab=i)
            click(52, 116)
            click(798, 35)
            native_shot("calendar", panel=630)
            click(52, 178)
            sway(
                '[app_id="tail-dashboard"] resize set width 860 px height 560 px, move position 0 0'
            )
            native_shot("compact", COMPACT)
            click(438, 35)
            native_shot("compact-calendar", COMPACT, panel=270)
            click(52, 178)
            sway(
                '[app_id="tail-dashboard"] resize set width 1220 px height 800 px, move position 0 0'
            )
            render_barrier()
            click(656, 35)
            native_shot("picker", panel=488)
            click(656, 315)
            click(731, 135)
            click(777, 90)
            native_shot("lagoon", light=True)
            saved = json.loads(Path(os.environ["TAILCTL_CATEGORIES_PATH"]).read_text())
            require(saved["scheme"] == "lagoon" and saved["light"] is True, "配色未保存")
            sway("kill")
            require(gui.wait(timeout=5) == 0, "窗口关闭异常")
        with app("gui"):
            native_shot("reloaded", light=True)


def web():
    from playwright.sync_api import sync_playwright

    with app("serve", "--listen", "127.0.0.1:0", stderr=subprocess.PIPE, text=True) as server:
        line = server.stderr.readline().strip()
        match = re.fullmatch(r"tailctl web dashboard listening on (http://127\.0\.0\.1:\d+)", line)
        require(match, f"服务启动异常 {line}")
        origin = match[1]
        with sync_playwright() as playwright:
            browser = playwright.chromium.launch(executable_path=os.environ["VISUAL_CHROMIUM"])
            page = browser.new_page(reduced_motion="reduce", service_workers="block")
            page.set_default_timeout(8000)
            errors = []
            page.on("pageerror", lambda err: errors.append(str(err)))
            page.route(
                "**/*",
                lambda route: (
                    route.continue_()
                    if route.request.url.startswith(origin + "/")
                    else route.abort()
                ),
            )
            try:
                page.goto(origin)
                page.locator(".metric", has_text="Tern").wait_for()
                for width in (1220, 375):
                    page.set_viewport_size({"width": width, "height": 800})
                    for view in ("overview", "apps", "pages", "tokens", "timeline"):
                        button = page.locator(f"nav [data-view={view}]")
                        button.click()
                        if view == "apps":
                            page.fill("#search", "Canvas")
                            page.locator("#titles .row", has_text="Canvas · 示例文档").wait_for()
                            require("Tern" not in page.inner_text("#ranks"), "搜索过滤失败")
                        if view == "pages":
                            page.locator("main", has_text="docs.example.test").wait_for()
                        require(button.get_attribute("aria-current") == "true", f"{view} 未选中")
                        web_shot(page, f"{view}-{width}", width, False)
                page.set_viewport_size({"width": 1220, "height": 800})
                page.select_option("#scheme", "lagoon")
                page.select_option("#mode", "light")
                page.reload()
                page.locator(".metric", has_text="Tern").wait_for()
                require(
                    page.input_value("#scheme") == "lagoon"
                    and page.input_value("#mode") == "light",
                    "刷新后配色未保留",
                )
                web_shot(page, "lagoon-reloaded", 1220, True)
                require(not errors, str(errors))
            except Exception as error:
                path = OUT / "web-failure.png"
                page.screenshot(path=path)
                record("浏览器检查", str(error), path, False)
                raise
            finally:
                browser.close()


def web_shot(page, name, width, light):
    path = OUT / f"web-{name}.png"
    page.screenshot(path=path)
    with Image.open(path) as frame:
        ink = content(frame, (width, 800), light, web=True)
    actual = page.evaluate("document.documentElement.scrollWidth")
    require(actual == width, f"页面溢出，内容 {actual}px，窗口 {width}px")
    require(not page.inner_text("#error"), page.inner_text("#error"))
    bg = page.evaluate("getComputedStyle(document.body).backgroundColor")
    require(bg == ("rgb(228, 246, 248)" if light else "rgb(19, 19, 32)"), f"底色 {bg}")
    record(name, f"内容宽度 {actual}px，正文前景像素 {ink}，底色 {bg}", path)


try:
    {"native": native, "web": web}[SUITE]()
    (Path.home() / "completed").touch()
finally:
    if SUITE == "native":
        subprocess.run(["swaymsg", "exit"], check=False, timeout=5)
