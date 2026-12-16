"""Fail closed when a capture is stale, blank, clipped or misaligned."""

import unittest
from datetime import datetime, timezone
from pathlib import Path
from tempfile import TemporaryDirectory

from check import fresh, isolated
from PIL import Image, ImageDraw
from pixels import content, donut, overlay


class Checks(unittest.TestCase):
    def test_stale(self):
        with TemporaryDirectory() as folder:
            out = Path(folder)
            fresh(out)
            (out / "old.png").touch()
            with self.assertRaises(ValueError):
                fresh(out)

    def test_private(self):
        with TemporaryDirectory() as folder:
            env = isolated(Path(folder))
            self.assertEqual(env["HOME"], folder)
            hour = datetime.now(timezone.utc).hour
            self.assertEqual(env["TZ"], f"UTC{hour - 12:+}")
            self.assertEqual(env["TAILCTL_MAGPIE_DISABLE"], "1")
            for key in ("DISPLAY", "WAYLAND_DISPLAY", "SWAYSOCK", "DBUS_SESSION_BUS_ADDRESS"):
                self.assertNotIn(key, env)

    def test_empty_body_or_wrong_size(self):
        frame = Image.new("RGB", (860, 560), "#131320")
        ImageDraw.Draw(frame).rectangle((20, 30, 75, 500), fill="white")
        with self.assertRaisesRegex(ValueError, "正文"):
            content(frame, (860, 560))
        with self.assertRaisesRegex(ValueError, "尺寸"):
            content(frame, (1220, 800))

    def test_partial_donut(self):
        frame = Image.new("RGB", (860, 560), "#131320")
        draw = ImageDraw.Draw(frame)
        draw.arc((504, 212, 624, 332), 0, 180, "#8a9cb2", width=14)
        with self.assertRaisesRegex(ValueError, "圆环"):
            donut(frame)
        draw.arc((504, 212, 624, 332), 180, 360, "#8a9cb2", width=14)
        donut(frame)

    def test_popup_edges(self):
        for offset in (0, 15):
            frame = Image.new("RGB", (860, 560), "#080810")
            ImageDraw.Draw(frame).rectangle((270 + offset, 62, 605 + offset, 421), fill="#343448")
            if offset:
                with self.assertRaisesRegex(ValueError, "边界"):
                    overlay(frame, 270)
            else:
                overlay(frame, 270)


if __name__ == "__main__":
    unittest.main()
