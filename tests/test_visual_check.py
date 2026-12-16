"""Exercise the real report entry point against disposable capture producers."""

import json
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


class VisualCheck(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.out = self.root / "run with spaces"
        self.script = self.root / "scripts/visual-check.py"
        self.capture = self.root / "scripts/visual-tail/check.py"
        self.capture.parent.mkdir(parents=True)
        shutil.copy(ROOT / "scripts/visual-check.py", self.script)
        self.shots = {
            "native": [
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
            ],
            "web": [
                f"{view}-{width}"
                for width in (1220, 375)
                for view in ("overview", "apps", "pages", "tokens", "timeline")
            ]
            + ["lagoon-reloaded"],
        }
        self.checks = [
            {
                "suite": suite,
                "name": name,
                "ok": True,
                "detail": "<test>",
                "image": f"{suite}-{name}.png",
            }
            for suite, names in self.shots.items()
            for name in names
        ]

    def run_check(self, *, color="gradient:", code=0, extra=(), after=""):
        self.capture.write_text(f"""
from pathlib import Path
import json, subprocess, sys
out = Path(sys.argv[1])
import shutil
subprocess.run(['magick', '-size', '100x80', {color!r}, str(out / 'sample.png')], check=True)
for suite, names in {self.shots!r}.items():
    for name in names:
        shutil.copyfile(out / 'sample.png', out / (suite+'-'+name+'.png'))
{after}
(out / 'results.json').write_text(json.dumps({{'checks': {self.checks!r}}}))
sys.exit({code})
""")
        return subprocess.run(
            [sys.executable, self.script, self.out, *extra],
            cwd=self.root,
            capture_output=True,
            text=True,
            check=False,
        )

    def assert_report(self, result, success=False):
        self.assertEqual(result.returncode == 0, success, result.stderr + result.stdout)
        self.assertIs(json.loads((self.out / "result.json").read_text())["ok"], success)
        return (self.out / "index.html").read_text()

    def test_new_only_and_escaped(self):
        html = self.assert_report(self.run_check(), True)
        self.assertIn("&lt;test&gt;", html)
        self.assertIn("native-overview.png", html)
        self.assertNotEqual(self.run_check(code=42).returncode, 0)
        self.assertEqual((self.out / "index.html").read_text(), html)

    def test_blank(self):
        self.assert_report(self.run_check(color="xc:white"))

    def test_transparent(self):
        self.assert_report(
            self.run_check(
                after="""
path = out / 'native-overview.png'
subprocess.run(['magick', path, '-alpha', 'set', '-channel', 'alpha', '-evaluate', 'set', '0', '+channel', path], check=True)
"""
            )
        )

    def test_missing(self):
        self.checks[0]["image"] = "missing.png"
        self.assert_report(self.run_check())

    def test_missing_suite(self):
        self.checks = [row for row in self.checks if row["suite"] == "native"]
        self.assert_report(self.run_check())

    def test_missing_scenario(self):
        self.checks.pop()
        self.assert_report(self.run_check())

    def test_outside_directory(self):
        self.checks[0]["image"] = "../elsewhere.png"
        self.assert_report(self.run_check())

    def test_failed_assertion(self):
        self.checks[1]["ok"] = False
        self.assert_report(self.run_check())

    def test_one_suite_failed(self):
        self.checks[-1]["ok"] = False
        self.assert_report(self.run_check(code=1))
        checks = json.loads((self.out / "result.json").read_text())["checks"]
        self.assertEqual([row["ok"] for row in checks], [True, False])

    def test_failed_process(self):
        self.assert_report(self.run_check(code=7))

    def test_corrupt(self):
        self.assert_report(
            self.run_check(after="(out / 'native-overview.png').write_bytes(b'broken')")
        )

    def test_old(self):
        self.assert_report(
            self.run_check(
                after="import os; os.utime(out / 'native-overview.png', (1,1))"
            )
        )

    def test_absolute(self):
        self.checks[0]["image"] = str(self.out / "tail/native-overview.png")
        self.assert_report(self.run_check())

    def combined(self, voice_names):
        voice = self.root / "voice"
        voice.mkdir()
        for folder, suites in [(self.root, ["native", "web"]), (voice, voice_names)]:
            (folder / "justfile").write_text(
                "visual-check out:\n    python3 fixture.py {{quote(out)}}\n"
            )
            (folder / "fixture.py").write_text(f"""
from pathlib import Path
import json, subprocess, sys
out = Path(sys.argv[1])
out.mkdir()
checks = []
for name in {suites!r}:
    image = name+'.png'
    subprocess.run(['magick', '-size', '100x80', 'gradient:', str(out / image)], check=True)
    checks.append(dict(name=name, ok=True, images=[image]))
(out / 'index.html').write_text('report')
(out / 'result.json').write_text(json.dumps(dict(ok=True, checks=checks)))
""")
        return self.run_check(extra=["--all", voice])

    def test_combined(self):
        html = self.assert_report(self.combined(["gpui", "web", "tauri", "eww"]), True)
        self.assertIn("voiceless/index.html", html)
        self.assertIn("tail/index.html", html)

    def test_partial_combined(self):
        self.assert_report(self.combined(["gpui", "web", "tauri"]))

    def test_duplicate_combined(self):
        self.assert_report(self.combined(["gpui", "web", "tauri", "eww", "gpui"]))

    def test_both_repos_attempted(self):
        voice = self.root / "voice"
        voice.mkdir()
        for folder in (self.root, voice):
            (folder / "justfile").write_text(
                "visual-check out:\n    touch attempted\n    exit 5\n"
            )
        html = self.assert_report(self.run_check(extra=["--all", voice]))
        self.assertTrue(
            (self.root / "attempted").exists() and (voice / "attempted").exists()
        )
        self.assertIn("voiceless.log", html)
        self.assertIn("tail.log", html)


if __name__ == "__main__":
    unittest.main()
