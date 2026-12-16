"""Pixel contracts for actual application windows at scale 1."""

from math import cos, sin, tau
from statistics import median


def require(condition, detail):
    if not condition:
        raise ValueError(detail)


def content(frame, size, light=False, web=False):
    require(frame.size == size, f"尺寸 {frame.size}，预期 {size}")
    body = frame.crop((10 if web else 100, 100 if web else 72, frame.width - 10, frame.height - 16))
    histogram = body.convert("L").histogram()
    ink = sum(histogram[:115] if light else histogram[145:])
    require(ink >= 300, f"正文缺少可读内容，前景像素 {ink}")
    return ink


def overlay(frame, x):
    # Compare the median on either side of all four edges so a single
    # bright glyph or a rounded corner cannot stand in for an actual panel.
    gray = frame.convert("L")

    def samples(coord, vertical):
        return median(
            gray.getpixel((coord, 242 + i) if vertical else (x + 168 + i, coord))
            for i in range(-145, 146)
        )

    diffs = [
        samples(edge + direction * 4, vertical) - samples(edge - direction * 4, vertical)
        for edge, direction, vertical in [
            (x, 1, True),
            (x + 336, -1, True),
            (62, 1, False),
            (422, -1, False),
        ]
    ]
    require(min(diffs) >= 10, f"弹窗边界偏移，四边亮度差 {diffs}")
    return f"({x},62) 336×360，四边亮度差 {diffs}"


def donut(frame):
    cx, cy = (564, 272) if frame.width == 860 else (744, 324)
    colors = [
        frame.getpixel((round(cx + 54 * cos(tau * i / 36)), round(cy + 54 * sin(tau * i / 36))))
        for i in range(36)
    ]
    filled = sum(color in {(138, 156, 178), (196, 181, 253), (2, 96, 117)} for color in colors)
    require(filled >= 32, f"圆环未完整显示 {filled}/36")
    return f"圆环采样 {filled}/36"
