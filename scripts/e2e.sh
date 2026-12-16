#!/usr/bin/env bash
# TaiL E2E anti-drift verification suite.
# Runs deterministically in CI (offline) and extends to live ActivityWatch / niri /
# Noctalia checks when running on a desktop session.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

BIN="${TAILCTL_BIN:-$ROOT/target/release/tailctl}"
TMP_DIR="$(mktemp -d /tmp/tailctl-e2e.XXXXXX)"
trap 'rm -rf "$TMP_DIR"' EXIT

pass() { printf '  [PASS] %s\n' "$1"; }
skip() { printf '  [SKIP] %s\n' "$1"; }
fail() { printf '  [FAIL] %s\n' "$1" >&2; exit 1; }

echo "==> 1. Format & Unit + Visual Invariant Tests"
cargo fmt --check
cargo test
pass "cargo fmt + cargo test (font, 7 views, HiDPI, donut, hit-boxes)"

echo "==> 2. Build & Dynamic Library Hygiene Check"
if [ -z "${TAILCTL_BIN:-}" ]; then
  cargo build --release --locked
fi
"$BIN" --version | grep -q '^tailctl ' || fail "--version output invalid"
# Ensure zero heavy C GUI libraries (no GTK/Qt/WebKit/Vulkan/X11) so GitHub Releases stays portable.
if ldd "$BIN" | grep -iE 'gtk|libQt|webkit|vulkan|xkb|xcb|fontconfig|libGL'; then
  fail "unexpected GUI shared library dependency linked into tailctl"
fi
pass "portable binary ($(du -h "$BIN" | cut -f1)) with minimal libc/libm/libgcc_s deps"

echo "==> 3. CLI Subcommand & Error Contract Check"
# Read to EOF before matching so grep -q cannot close the CLI's stdout early.
help_output=$("$BIN" --help)
grep -q 'tailctl open' <<<"$help_output" || fail "missing open in --help"
grep -q 'tailctl donut' <<<"$help_output" || fail "missing donut in --help"
grep -q 'tailctl update' <<<"$help_output" || fail "missing update in --help"
if "$BIN" donut >/dev/null 2>&1; then
  fail "donut without --out must fail"
fi
pass "CLI help & argument contracts"

python3 - "$BIN" "$TMP_DIR" <<'PY'
import datetime, json, os, pathlib, subprocess, sys
binary, root = sys.argv[1:]
env = dict(os.environ, XDG_STATE_HOME=root, PATH='', TZ='UTC')
today = datetime.datetime.now(datetime.timezone.utc).date().isoformat()
def quota(*args, payload=None):
    return subprocess.check_output([binary, 'quota', *args], env=env, input=json.dumps(payload), text=True)
for fraction in (0.85, 0.60):
    line = quota('--statusline', payload={'email':'private@example.com', 'quota':{
        'gemini-weekly':{'remaining_fraction':fraction,'reset_time':'2099-12-25T00:00:00Z'},
        '3p-5h':{'remaining_fraction':1,'disabled':True},
    }})
assert '60.00%' in line and '已停用' in line and '100%' not in line
path = pathlib.Path(root, 'tailctl', 'antigravity', today+'.json')
assert path.stat().st_mode & 0o777 == 0o600
assert 'private' not in path.read_text()
assert not quota('--statusline', payload={'agent_state':'initializing'})
report = json.loads(quota('--date', today, '--json'))
windows = {w['id']: w for w in report['windows']}
assert windows['gemini-weekly']['observed_used_pp'] == 25
assert windows['3p-5h']['remaining_fraction'] is None
assert '未提供固定日限额' in quota('--date', today)
assert not report.get('magpie')
# An explicit date is local even with a remote host selected and no SSH or agy on PATH.
preview = json.loads(quota('--date', today, '--magpie-host', 'offline', '--rings', root))
assert preview['windows'][0]['disabled'] and preview['windows'][1]['remaining_fraction'] == 0.60
import struct
for i in (1, 2):
    png = pathlib.Path(root, f'tail-quota-{i}.png').read_bytes()
    assert png[:8] == b'\x89PNG\r\n\x1a\n' and struct.unpack('>II', png[16:24]) == (104,104)
PY
pass "offline Antigravity status line, private daily history and disabled quotas"

echo "==> 4. Live ActivityWatch + Snapshot + Donut PNG Check"
if curl -sf --max-time 2 http://127.0.0.1:5600/api/0/info >/dev/null 2>&1; then
  STATUS_JSON="$("$BIN" status --json)"
  python3 -c '
import json, sys
d = json.loads(sys.argv[1])
for k in ("date", "status", "active_seconds", "idle_seconds", "top_apps", "aw"):
    assert k in d, f"missing key {k}"
assert isinstance(d["top_apps"], list), "top_apps must be list"
assert d["aw"].get("server_online") is True, "AW server should report online"
assert isinstance(d["aw"].get("watchers"), list) and len(d["aw"]["watchers"]) >= 1, "AW watchers missing"
' "$STATUS_JSON"
  pass "tailctl status --json schema, top_apps & AW heartbeats"

  "$BIN" export > "$TMP_DIR/apps.csv"
  "$BIN" export --json > "$TMP_DIR/dashboard.json"
  python3 - "$TMP_DIR" <<'PY'
import csv, json, pathlib, sys
root = pathlib.Path(sys.argv[1])
with (root / 'apps.csv').open(newline='') as source:
    report = csv.DictReader(source)
    assert report.fieldnames == ['date','app_id','display_name','category','seconds','duration','share_pct']
    assert all(float(row['seconds']) >= 0 and row['category'] for row in report)
data = json.loads((root / 'dashboard.json').read_text())
assert 0 <= data['focus']['focus_score'] <= 100
assert len(data['snapshot']['timeline']) == 24
assert abs(sum(a['seconds'] for a in data['apps']) - sum(c['seconds'] for c in data['categories'])) < 0.01
PY
  pass "CSV export and JSON dashboard aggregates"

  "$BIN" donut --out "$TMP_DIR/donut.png" --size 136
  python3 -c '
import struct, sys
data = open(sys.argv[1], "rb").read()
assert data[:8] == b"\x89PNG\r\n\x1a\n"
w, h = struct.unpack(">II", data[16:24])
assert (w, h) == (272, 272), f"expected 272x272 2x HiDPI donut, got {w}x{h}"
assert len(data) > 2000, f"donut PNG too small: {len(data)}"
' "$TMP_DIR/donut.png"
  pass "tailctl donut 2x HiDPI PNG (272x272)"

  "$BIN" gui --snapshot "$TMP_DIR/overview.png"
  python3 -c '
import struct, sys
data = open(sys.argv[1], "rb").read()
assert data[:8] == b"\x89PNG\r\n\x1a\n"
w, h = struct.unpack(">II", data[16:24])
assert (w, h) == (1525, 1000), f"expected 1525x1000 1.25x HiDPI snapshot, got {w}x{h}"
assert len(data) > 40000, f"snapshot PNG unexpectedly small: {len(data)}"
' "$TMP_DIR/overview.png"
  pass "tailctl gui --snapshot 1.25x HiDPI PNG (1525x1000)"
else
  skip "ActivityWatch not running on 127.0.0.1:5600"
fi

echo "==> 5. Noctalia Plugin Lint Check"
NOCTALIA_PLUGIN="$HOME/nix-config/home/linux/gui/base/noctalia/plugins/desktop"
if command -v noctalia >/dev/null 2>&1 && [ -d "$NOCTALIA_PLUGIN" ]; then
  noctalia plugins lint "$NOCTALIA_PLUGIN"
  pass "noctalia plugins lint (0 errors, 0 warnings)"
else
  skip "noctalia CLI or plugin directory not present"
fi

echo "ALL E2E CHECKS PASSED."
