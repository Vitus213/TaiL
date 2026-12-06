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
pass "cargo fmt + cargo test (font, 5 views, HiDPI, donut, hit-boxes)"

echo "==> 2. Build & Dynamic Library Hygiene Check"
if [ ! -x "$BIN" ]; then
  cargo build --release
fi
"$BIN" --version | grep -q '^tailctl ' || fail "--version output invalid"
# Ensure zero heavy C GUI libraries (no GTK/Qt/WebKit/Vulkan/X11) so GitHub Releases stays portable.
if ldd "$BIN" | grep -iE 'gtk|webkit|vulkan|xkb|xcb|fontconfig|libGL'; then
  fail "unexpected GUI shared library dependency linked into tailctl"
fi
pass "portable binary ($(du -h "$BIN" | cut -f1)) with minimal libc/libm/libgcc_s deps"

echo "==> 3. CLI Subcommand & Error Contract Check"
"$BIN" --help | grep -q 'tailctl open' || fail "missing open in --help"
"$BIN" --help | grep -q 'tailctl donut' || fail "missing donut in --help"
"$BIN" --help | grep -q 'tailctl update' || fail "missing update in --help"
if "$BIN" donut >/dev/null 2>&1; then
  fail "donut without --out must fail"
fi
pass "CLI help & argument contracts"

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
