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
assert preview["ring_tips"] == ["上游停用", "剩余 60.00% · 12-25 00:00 重置"]
assert preview["ring_resets"] == ["", "12-25"]
assert len(preview["ring_resets"]) == len(preview["ring_tips"])
import struct
for i in (1, 2):
    png = pathlib.Path(root, f'tail-quota-{i}.png').read_bytes()
    assert png[:8] == b'\x89PNG\r\n\x1a\n' and struct.unpack('>II', png[16:24]) == (104,104)
PY
pass "offline Antigravity status line, private daily history and disabled quotas"

python3 - "$BIN" "$TMP_DIR" <<'PY'
import datetime, json, os, pathlib, struct, subprocess, sys

binary, root = sys.argv[1:]
cached_state = pathlib.Path(root, "cached-state")
cached_rings = pathlib.Path(root, "cached-rings")
cached_state.mkdir(parents=True, exist_ok=True)
cached_rings.mkdir(parents=True, exist_ok=True)

env = dict(os.environ, XDG_STATE_HOME=str(cached_state), PATH="", TZ="UTC")
now = datetime.datetime.now(datetime.timezone.utc)
yesterday = (now.date() - datetime.timedelta(days=1)).isoformat()
tomorrow = (now.date() + datetime.timedelta(days=1)).isoformat()

# 1. Empty cache fails cleanly offline without invoking agy or ssh.
empty = subprocess.run(
    [binary, "quota", "--cached", "--magpie-host", "offline", "--rings", str(cached_rings)],
    env=env, capture_output=True, text=True,
)
assert empty.returncode != 0 and "暂无本地额度缓存" in empty.stderr, (empty.returncode, empty.stderr)

# 2. Yesterday fallback + expired normalization + future date ignored.
ag_dir = cached_state / "tailctl" / "antigravity"
ag_dir.mkdir(parents=True, exist_ok=True)
yesterday_ts = f"{yesterday}T12:00:00+00:00"
(ag_dir / f"{yesterday}.json").write_text(json.dumps({
    "first_observed_at": yesterday_ts,
    "observed_at": yesterday_ts,
    "windows": [
        {
            "id": "ag-5h",
            "group": "Gemini Models",
            "window": "5h",
            "remaining_fraction": 0.40,
            "remaining_amount": None,
            "reset_time": "2020-01-01T00:00:00+00:00",
            "disabled": False,
            "observed_used_pp": None,
            "observed_used_amount": None,
        },
        {
            "id": "ag-weekly",
            "group": "Gemini Models",
            "window": "weekly",
            "remaining_fraction": 0.72,
            "remaining_amount": None,
            "reset_time": "2099-12-25T00:00:00+00:00",
            "disabled": False,
            "observed_used_pp": 10.0,
            "observed_used_amount": None,
        },
    ],
}))
(ag_dir / f"{tomorrow}.json").write_text(json.dumps({
    "first_observed_at": f"{tomorrow}T01:00:00+00:00",
    "observed_at": f"{tomorrow}T01:00:00+00:00",
    "windows": [
        {
            "id": "future-window",
            "group": "Future",
            "window": "weekly",
            "remaining_fraction": 0.99,
            "remaining_amount": None,
            "reset_time": "2099-12-26T00:00:00+00:00",
            "disabled": False,
            "observed_used_pp": None,
            "observed_used_amount": None,
        },
    ],
}))

out = subprocess.check_output(
    [binary, "quota", "--cached", "--magpie-host", "offline", "--rings", str(cached_rings)],
    env=env, text=True,
)
preview = json.loads(out)
assert preview["observed_at"].startswith(yesterday), preview["observed_at"]
assert len(preview["windows"]) == 2
assert preview["windows"][0].get("expired") is True
assert preview["windows"][0]["remaining_fraction"] is None
assert preview["windows"][1].get("expired", False) is False
assert preview["windows"][1]["remaining_fraction"] == 0.72
assert len(preview["ring_tips"]) == 2
assert len(preview["ring_resets"]) == 2
assert preview["ring_resets"][0] == ""
assert preview["ring_resets"][1] == "12-25"
assert "01-01 00:00" in preview["ring_tips"][0]
assert preview["ring_tips"][1] == "剩余 72.00% · 12-25 00:00 重置"
for i in (1, 2):
    png = (cached_rings / f"tail-quota-{i}.png").read_bytes()
    assert png[:8] == b"\x89PNG\r\n\x1a\n" and struct.unpack(">II", png[16:24]) == (104, 104)
PY
pass "offline quota --cached cross-midnight fallback, expiry normalization, and ring PNGs"

python3 - "$BIN" "$TMP_DIR" <<'PY'
import datetime, http.server, json, os, pathlib, subprocess, sys, threading

binary, root = sys.argv[1:]
today = datetime.datetime.now(datetime.timezone.utc).date().isoformat()
ts = f"{today}T10:15:00Z"

agy_root = pathlib.Path(root, "agy-fixture")
logs = agy_root / "brain" / "deadbeef-1111-2222-3333-444455556666" / ".system_generated" / "logs"
logs.mkdir(parents=True, exist_ok=True)
(logs / "transcript.jsonl").write_text("\n".join([
    json.dumps({
        "type": "PLANNER_RESPONSE", "status": "DONE", "created_at": ts,
        "model": "gemini-4-neon-high", "input_tokens": 1200, "output_tokens": 300,
        "cache_read_tokens": 4500, "response": "SECRET_E2E_PROMPT",
    }),
    json.dumps({
        "type": "CHECKPOINT", "status": "DONE", "created_at": ts,
        "input_tokens": 100, "output_tokens": 50, "cache_read_tokens": 850,
    }),
    json.dumps({
        "type": "PLANNER_RESPONSE", "status": "DONE", "created_at": ts,
        "model": "codex/gpt-6.3-astra", "input_tokens": 9000, "output_tokens": 1000,
        "cache_read_tokens": 50000,
    }),
    json.dumps({
        "type": "CHECKPOINT", "status": "DONE", "created_at": ts,
        "input_tokens": 400, "output_tokens": 100, "cache_read_tokens": 500,
    }),
]) + "\n")

class MockAw(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        body = b'{"version":"0.13.2","hostname":"e2e-mock"}' if self.path.startswith("/api/0/info") else b"{}"
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def log_message(self, *args):
        pass

server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), MockAw)
port = server.server_address[1]
thread = threading.Thread(target=server.serve_forever, daemon=True)
thread.start()
try:
    aw_url = f"http://127.0.0.1:{port}"
    env = dict(os.environ, TZ="UTC", TAILCTL_MAGPIE_DISABLE="1", TAILCTL_AGY_DIR=str(agy_root))
    env.pop("TAILCTL_AGY_DISABLE", None)

    export_raw = subprocess.check_output(
        [binary, "--server", aw_url, "--host", "e2e-mock", "export", "--date", today, "--json"],
        env=env, text=True,
    )
    assert "deadbeef-1111" not in export_raw and "SECRET_E2E_PROMPT" not in export_raw
    tok = json.loads(export_raw)["tokens"]
    assert tok["available"] is True and tok["source"] == "agy", tok
    assert tok["requests"] == 2 and tok["total_tokens"] == 7000, tok
    assert tok["input_tokens"] == 1300 and tok["output_tokens"] == 350 and tok["cache_read_tokens"] == 5350, tok
    assert len(tok["models"]) == 1, tok["models"]
    assert tok["models"][0]["model"] == "gemini-4-neon-high" and tok["models"][0]["provider"] == "antigravity"
    assert tok["agents"] == [{"agent": "agy", "requests": 2, "total_tokens": 7000}], tok["agents"]

    status_out = json.loads(subprocess.check_output(
        [binary, "--server", aw_url, "--host", "e2e-mock", "status", "--json"],
        env=env, text=True,
    ))
    assert status_out["tokens_available"] is True
    assert status_out["tokens_today"] == 7000
    assert status_out["requests_today"] == 2
    assert status_out["tokens_text"] == "7.0K"

    disabled_env = dict(env, TAILCTL_AGY_DISABLE="1")
    disabled_out = json.loads(subprocess.check_output(
        [binary, "--server", aw_url, "--host", "e2e-mock", "status", "--json"],
        env=disabled_env, text=True,
    ))
    assert disabled_out["tokens_available"] is False and disabled_out["tokens_today"] == 0
finally:
    server.shutdown()
    server.server_close()
PY
pass "offline Antigravity local token stats (native counted, BYOK excluded, agy agent, zero PII)"

python3 - "$BIN" "$TMP_DIR" <<'PY'
import datetime, json, os, pathlib, re, socket, stat, subprocess, sys, time, urllib.request

binary, root = sys.argv[1:]
home = pathlib.Path(root, "token-history-home")
cache = home / "cache"
agy_root = pathlib.Path(root, "token-history-agy")
usage = pathlib.Path(root, "token-history-magpie")
for d in (home, cache, agy_root, usage):
    d.mkdir(parents=True, exist_ok=True)

now = datetime.datetime.now(datetime.timezone.utc).date()
day = lambda n: (now - datetime.timedelta(days=n)).isoformat()
session = "deadbeef-aaaa-bbbb-cccc-ddddeeeeffff"
logs = agy_root / "brain" / session / ".system_generated" / "logs"
logs.mkdir(parents=True, exist_ok=True)
(logs / "transcript.jsonl").write_text("\n".join([
    json.dumps({"type": "PLANNER_RESPONSE", "status": "DONE", "created_at": f"{day(1)}T09:00:00Z", "model": "e2e-model-a",
                "input_tokens": 500, "output_tokens": 100, "cache_read_tokens": 1400, "response": "SECRET_E2E_PROMPT"}),
    json.dumps({"type": "USER_INPUT", "created_at": f"{day(0)}T10:00:00Z", "text": "SECRET_E2E_PROMPT"}),
    json.dumps({"type": "PLANNER_RESPONSE", "status": "DONE", "created_at": f"{day(0)}T10:15:00Z", "model": "e2e-model-a",
                "input_tokens": 1200, "output_tokens": 300, "cache_read_tokens": 4500}),
    json.dumps({"type": "CHECKPOINT", "status": "DONE", "created_at": f"{day(0)}T10:20:00Z",
                "input_tokens": 100, "output_tokens": 50, "cache_read_tokens": 850}),
]) + "\n")
(usage / "usage.jsonl").write_text("\n".join(json.dumps(e) for e in [
    {"t": f"{day(0)}T11:00:00", "in": 1000, "out": 200, "cache_read": 3000, "cache_write": 100,
     "model": "e2e-model-b", "provider": "e2e-provider", "agent": "e2e-agent", "session": session,
     "prompt": "SECRET_E2E_PROMPT"},
]) + "\n")

with socket.socket() as s:
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
env = {k: v for k, v in os.environ.items() if not k.startswith("TAILCTL_")}
env.update(HOME=str(home), XDG_CACHE_HOME=str(cache), XDG_CONFIG_HOME=str(home / "config"),
           XDG_DATA_HOME=str(home / "data"), XDG_STATE_HOME=str(home / "state"), TZ="UTC",
           TAILCTL_MAGPIE_HOST="local", TAILCTL_MAGPIE_PATH=str(usage / "usage.jsonl"),
           TAILCTL_AGY_DIR=str(agy_root))
server = subprocess.Popen([binary, "serve", "--listen", f"127.0.0.1:{port}"],
                          env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
try:
    base = f"http://127.0.0.1:{port}"
    get = lambda path: urllib.request.urlopen(base + path, timeout=20).read()
    for _ in range(100):
        try:
            get("/api/health")
            break
        except OSError:
            if server.poll() is not None:
                raise AssertionError("tailctl serve exited early")
            time.sleep(0.1)
    else:
        raise AssertionError("tailctl serve did not start")

    DAY = {"requests": 3, "total_tokens": 11300, "input_tokens": 2300, "output_tokens": 550,
           "cache_read_tokens": 8350, "cache_write_tokens": 100, "active_days": 1,
           "daily_avg_tokens": 11300, "peak_date": day(0), "peak_tokens": 11300}
    DAY_FIELDS = ("date", "range", "range_start", "range_end", "source", "available", "error", "requests",
                  "input_tokens", "output_tokens", "cache_read_tokens", "cache_write_tokens", "total_tokens",
                  "active_days", "daily_avg_tokens", "peak_date", "peak_tokens", "heatmap_days", "trend",
                  "models", "agents", "hourly_tokens", "day_total_tokens", "day_requests")
    DAY_USAGE = {"date", "requests", "total_tokens", "input_tokens", "output_tokens", "cache_read_tokens", "cache_write_tokens"}
    MODEL = {"model", "provider", "requests", "input_tokens", "output_tokens", "cache_read_tokens", "cache_write_tokens", "total_tokens"}
    AGENT = {"agent", "requests", "total_tokens"}
    summaries = {}
    for name in ("day", "week", "month", "year"):
        raw = get(f"/api/tokens/history?date={day(0)}&range={name}")
        h = summaries[name] = json.loads(raw)
        assert set(DAY_FIELDS) <= set(h), sorted(set(DAY_FIELDS) - set(h))
        assert h["range"] == name and h["date"] == day(0) and h["available"] is True and h["error"] is None, h
        assert "magpie@local" in h["source"] and "agy" in h["source"], h["source"]
        for bucket in h["heatmap_days"] + h["trend"]:
            assert DAY_USAGE <= set(bucket), bucket
        for m in h["models"]:
            assert MODEL <= set(m), m
        for a in h["agents"]:
            assert AGENT <= set(a), a
        assert isinstance(h["hourly_tokens"], list) and len(h["hourly_tokens"]) == 24, h["hourly_tokens"]
        first, last = h["heatmap_days"][0]["date"], h["heatmap_days"][-1]["date"]
        # Monday-first grid ending on the Sunday of the anchor week.
        assert len(h["heatmap_days"]) == 371 and (datetime.date.fromisoformat(first).weekday() == 0), (first, last)
        assert day(0) <= last <= day(-6) and last == (datetime.date.fromisoformat(first) + datetime.timedelta(days=370)).isoformat()
        today = next(d for d in h["heatmap_days"] if d["date"] == day(0))
        assert today["total_tokens"] == 11300 and today["requests"] == 3, today
        assert h["day_total_tokens"] == 11300 and h["day_requests"] == 3
        assert sum(h["hourly_tokens"]) == 11300 and h["hourly_tokens"][10] == 7000 and h["hourly_tokens"][11] == 4300
        # Yesterday's agy usage counts only when it falls inside the requested range.
        yesterday_in = name in ("week", "year") or (name == "month" and day(1)[:7] == day(0)[:7])
        agy_total = 7000 + (2000 if yesterday_in else 0)
        assert [(m["model"], m["provider"], m["total_tokens"]) for m in h["models"]] == [
            ("e2e-model-a", "antigravity", agy_total), ("e2e-model-b", "e2e-provider", 4300)], h["models"]
        assert h["agents"] == [{"agent": "agy", "requests": 2 + yesterday_in, "total_tokens": agy_total},
                               {"agent": "e2e-agent", "requests": 1, "total_tokens": 4300}], h["agents"]
        if name == "day":
            for k, v in DAY.items():
                assert h[k] == v, (name, k, h.get(k), v)
            assert h["range_start"] == h["range_end"] == day(0) and len(h["trend"]) == 7
        elif name == "week":
            assert h["range_start"] == day(6) and h["range_end"] == day(0) and len(h["trend"]) == 7
            assert h["total_tokens"] == 13300 and h["requests"] == 4 and h["active_days"] == 2
            assert h["daily_avg_tokens"] == 6650 and h["peak_date"] == day(0) and h["peak_tokens"] == 11300
        elif name == "month":
            assert h["range_start"] == day(0)[:7] + "-01" and h["range_end"][:7] == day(0)[:7]
            assert len(h["trend"]) == int(h["range_end"][8:]) and h["total_tokens"] >= 11300
        else:
            assert len(h["trend"]) == 12 and all(re.fullmatch(r"\d{4}-\d{2}", t["date"]) for t in h["trend"])
            sy, sm = divmod(int(day(0)[:4]) * 12 + int(day(0)[5:7]) - 12, 12)  # month start, 11 months back
            assert h["range_start"] == f"{sy:04d}-{sm + 1:02d}-01"
            assert h["range_end"] == day(0) and h["total_tokens"] == 13300 and h["active_days"] == 2
            assert h["trend"][-1]["date"] == day(0)[:7]

    default_range = json.loads(get(f"/api/tokens/history?date={day(0)}"))
    assert default_range["range"] == "day", default_range["range"]

    html = get("/").decode()
    for i in range(5):
        assert f"--heat-{i}:" in html, f"--heat-{i}"
    for rid, label in (("day", "1天"), ("week", "7天"), ("month", "1月"), ("year", "1年")):
        assert f"['{rid}','{label}']" in html, rid

    files = sorted((cache / "tailctl").glob("*history-*.json"))
    names = {f.name.split("-history")[0] for f in files}
    assert names == {"agy", "magpie"}, files
    for f in files:
        text = f.read_text()
        assert stat.S_IMODE(f.stat().st_mode) == 0o600, oct(f.stat().st_mode)
        for leak in (session, "SECRET_E2E_PROMPT", "transcript.jsonl", str(agy_root), "USER_INPUT"):
            assert leak not in text, (f.name, leak)
    agy_disk = next(f for f in files if f.name.startswith("agy")).read_text()
    assert str(logs.relative_to(agy_root)) not in agy_disk
finally:
    server.terminate()
    try:
        server.wait(timeout=5)
    except subprocess.TimeoutExpired:
        server.kill()
        server.wait()
PY
pass "offline token history API (4 ranges), --heat-0..4 + range switcher, zero-PII 0600 history caches"

python3 - "$BIN" "$TMP_DIR" <<'PY'
import datetime, json, os, pathlib, re, socket, stat, subprocess, sys, time, urllib.request

binary, root = sys.argv[1:]
home = pathlib.Path(root, "overview-heatmap-home")
cache = home / "cache"
agy_root = pathlib.Path(root, "overview-heatmap-agy")
usage = pathlib.Path(root, "overview-heatmap-magpie")
for d in (home, cache, agy_root, usage):
    d.mkdir(parents=True, exist_ok=True)

now = datetime.datetime.now(datetime.timezone.utc).date()
day = lambda n: (now - datetime.timedelta(days=n)).isoformat()
logs = agy_root / "brain" / "deadbeef-1111-2222-3333-444455556666" / ".system_generated" / "logs"
logs.mkdir(parents=True, exist_ok=True)
(logs / "transcript.jsonl").write_text(json.dumps({
    "type": "PLANNER_RESPONSE", "status": "DONE", "created_at": f"{day(1)}T09:00:00Z", "model": "e2e-model-a",
    "input_tokens": 2000, "output_tokens": 500, "cache_read_tokens": 1500, "response": "SECRET_E2E_PROMPT"}) + "\n")
(usage / "usage.jsonl").write_text(json.dumps({
    "t": f"{day(0)}T11:00:00", "in": 5000, "out": 1000, "cache_read": 1000, "cache_write": 100,
    "model": "e2e-model-b", "provider": "e2e-provider", "agent": "e2e-agent",
    "session": "deadbeef-1111-2222-3333-444455556666", "prompt": "SECRET_E2E_PROMPT"}) + "\n")

# A bound-then-released port keeps ActivityWatch unreachable so the merge must be source-aware.
with socket.socket() as s:
    s.bind(("127.0.0.1", 0))
    dead_aw = s.getsockname()[1]
with socket.socket() as s:
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
env = {k: v for k, v in os.environ.items() if not k.startswith("TAILCTL_")}
env.update(HOME=str(home), XDG_CACHE_HOME=str(cache), XDG_CONFIG_HOME=str(home / "config"),
           XDG_DATA_HOME=str(home / "data"), XDG_STATE_HOME=str(home / "state"), TZ="UTC",
           TAILCTL_MAGPIE_HOST="local", TAILCTL_MAGPIE_PATH=str(usage / "usage.jsonl"),
           TAILCTL_AGY_DIR=str(agy_root))
server = subprocess.Popen([binary, "--server", f"http://127.0.0.1:{dead_aw}", "serve", "--listen", f"127.0.0.1:{port}"],
                          env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
try:
    base = f"http://127.0.0.1:{port}"
    get = lambda path: urllib.request.urlopen(base + path, timeout=20).read()
    for _ in range(100):
        try:
            get("/api/health")
            break
        except OSError:
            if server.poll() is not None:
                raise AssertionError("tailctl serve exited early")
            time.sleep(0.1)
    else:
        raise AssertionError("tailctl serve did not start")

    html = get("/").decode()
    for i in range(5):
        assert f"--token-heat-{i}:" in html, f"--token-heat-{i}"
    for token in ("活动节奏", "['dual','双维']", "['screen','时长']", "['tokens','Token']", "['month','月']", "['year','年']",
                  "overview/heatmap", "linear-gradient(135deg,var(--tl) 50%,var(--br) 50%)", "周节奏", "data-mode", "aria-pressed"):
        assert token in html, token

    FIELDS = {"date", "range", "range_start", "range_end", "days", "total_active_seconds", "screen_active_days",
              "goal_met_days", "avg_active_seconds", "total_tokens", "token_active_days", "avg_tokens", "synergy_days",
              "peak_screen_date", "peak_token_date", "source", "available"}
    DAY = {"date", "active_seconds", "token_total", "token_requests", "goal_met"}
    TODAY, YESTERDAY = 5000 + 1000 + 1000 + 100, 2000 + 500 + 1500
    summaries = {}
    for name in ("year", "month"):
        started = time.monotonic()
        raw = get(f"/api/overview/heatmap?date={day(0)}&range={name}")
        elapsed = time.monotonic() - started
        assert elapsed < 15, elapsed  # Unreachable AW must fall through its timeout cleanly.
        h = summaries[name] = json.loads(raw)
        assert FIELDS <= set(h), sorted(FIELDS - set(h))
        assert h["range"] == name and h["date"] == day(0), (h["range"], h["date"])
        dates = [d["date"] for d in h["days"]]
        assert len(dates) == 371 and dates == sorted(dates) and len(set(dates)) == 371, (len(dates), dates[0], dates[-1])
        assert datetime.date.fromisoformat(dates[0]).weekday() == 0
        assert dates[-1] == (datetime.date.fromisoformat(dates[0]) + datetime.timedelta(days=370)).isoformat()
        assert all(DAY <= set(d) for d in h["days"])
        # AW is offline: every screen-derived aggregate stays zero and the source names tokens only.
        assert h["source"] == "tokens" and h["available"] is True, (h["source"], h["available"])
        assert h["total_active_seconds"] == 0 and h["screen_active_days"] == 0 and h["goal_met_days"] == 0, h
        assert h["avg_active_seconds"] == 0 and h["synergy_days"] == 0 and h["peak_screen_date"] is None, h
        assert all(d["active_seconds"] == 0 and d["goal_met"] is False for d in h["days"])
        assert day(0) in dates and day(1) in dates
        by_date = {d["date"]: d for d in h["days"]}
        # Magpie lands on today (5000+1000+1000+100), agy on yesterday (2000+500+1500).
        assert by_date[day(0)]["token_total"] == TODAY and by_date[day(0)]["token_requests"] == 1, by_date[day(0)]
        assert by_date[day(1)]["token_total"] == YESTERDAY and by_date[day(1)]["token_requests"] == 1, by_date[day(1)]
        same_month = day(0)[:7] == day(1)[:7]
        both = name == "year" or same_month
        expect = {"total_tokens": TODAY + (YESTERDAY if both else 0),
                  "token_active_days": 2 if both else 1,
                  "avg_tokens": (TODAY + YESTERDAY) // 2 if both else TODAY,
                  "peak_token_date": day(0)}
        for k, v in expect.items():
            assert h[k] == v, (name, k, h.get(k), v)
        if name == "year":
            assert h["range_start"] == dates[0] and h["range_end"] == day(0), h
        else:
            assert h["range_start"] == day(0)[:7] + "-01" and h["range_end"][:7] == day(0)[:7], h
    cold = time.monotonic()
    get(f"/api/overview/heatmap?date={day(0)}&range=year")
    warm = time.monotonic() - cold
    assert warm < 1, warm  # 60s TTL cache serves repeats without re-walking token history.

    # AW daily history cache: 0600, date -> seconds only, zero PII keys or fixture secrets.
    files = sorted((cache / "tailctl").glob("aw-history-*.json"))
    for f in files:
        text = f.read_text()
        assert stat.S_IMODE(f.stat().st_mode) == 0o600, (f.name, oct(f.stat().st_mode))
        for leak in ("title", "window", "url", "app", "SECRET_E2E_PROMPT", "deadbeef", str(agy_root), str(usage)):
            assert leak not in text, (f.name, leak)
        if f.stat().st_size:
            for key, value in json.loads(text).items():
                assert re.fullmatch(r"\d{4}-\d{2}-\d{2}", key) and isinstance(value, (int, float)), (key, value)
    assert not list((cache / "tailctl").glob("*.tmp.*")), "AW history cache write was not atomic"
finally:
    server.terminate()
    try:
        server.wait(timeout=5)
    except subprocess.TimeoutExpired:
        server.kill()
PY
pass "offline overview heatmap API (year+month, 371 ascending days, source-aware merge, clean AW fallback, 0600 zero-PII AW cache)"

# Real-desktop AW daily history cache hygiene (only present once the live dashboard has run).
AW_CACHE_DIR="${XDG_CACHE_HOME:-$HOME/.cache}/tailctl"
AW_CACHE_HITS=0
for f in "$AW_CACHE_DIR"/aw-history-*.json; do
  [ -e "$f" ] || continue
  AW_CACHE_HITS=$((AW_CACHE_HITS + 1))
  [ "$(stat -c %a "$f")" = "600" ] || fail "$f is not mode 600"
  grep -qiE '"(title|window|url|app)"|SECRET_E2E' "$f" && fail "$f contains PII fields" || true
done
pass "AW daily history cache hygiene ($AW_CACHE_HITS aw-history-*.json file(s), 0600, zero PII)"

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

echo "==> 4b. Data Archive (offline, deterministic)"
GIT_BIN="$(command -v git)"
python3 - "$BIN" "$TMP_DIR" "$GIT_BIN" <<'PY'
import datetime, json, os, pathlib, socket, subprocess, sys, threading, urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

binary, tmp, git_bin = sys.argv[1:]
root = pathlib.Path(tmp, "archive-e2e")
root.mkdir()
env = dict(os.environ, TZ="UTC", XDG_CACHE_HOME=str(root / "cache"),
           XDG_STATE_HOME=str(root / "state"), XDG_DATA_HOME=str(root / "data"),
           XDG_CONFIG_HOME=str(root / "config"), TAILCTL_ARCHIVE_IGNORE_DOMAINS="",
           TAILCTL_MAGPIE_HOST="local", TAILCTL_MAGPIE_PATH=str(root / "usage.jsonl"),
           TAILCTL_AGY_DISABLE="1", TAILCTL_ARCHIVE_DIR="")
# Only git on PATH: no agy, no ssh.
env["PATH"] = os.path.dirname(git_bin)
for d in ("cache", "state", "data", "config"):
    (root / d).mkdir()

host = "e2ehost"
today = datetime.datetime.now(datetime.timezone.utc).date()
past = today - datetime.timedelta(days=10)
ps = past.isoformat()
NAMES = ["Super Secret Window Title XYZ", "http://secret.example.com/private?token=abc",
         "https://mail.corp.local/inbox", "alice@example.com"]

# --- deterministic mock ActivityWatch (aw-server-rust query subset) ---
def ts_ns(s):
    return int(datetime.datetime.fromisoformat(s.replace("Z", "+00:00")).timestamp() * 1e9)
def ev(start, dur, **data):
    return {"timestamp": start, "duration": dur, "data": data}
def iso(h, m=0):
    return f"{ps}T{h:02d}:{m:02d}:00Z"
WINDOWS = [
    ev(iso(1), 1800, app="firefox", title=NAMES[0], url=NAMES[1]),
    ev(iso(1, 30), 1800, app="firefox", title=NAMES[1], url=NAMES[2]),
    ev(iso(2), 600, app="Alacritty", title=f"vim {NAMES[3]}", url=None),
    ev(iso(9), 900, app="gimp", title=NAMES[3]),
    ev(iso(20), 1200, app=" firefox ".strip(), title=NAMES[1]),
]
AFK = [ev(iso(0), 3600, status="afk"), ev(iso(1), 9000, status="not-afk"), ev(iso(20), 3600, status="not-afk")]
WEB = [ev(iso(1), 1800, url=NAMES[1], title=NAMES[0], audible=False, tabCount=3),
       ev(iso(1, 30), 1500, url=NAMES[2], title=NAMES[0], audible=False, tabCount=1),
       ev(iso(2), 300, url="https://example.org/docs?a=b#frag", title=NAMES[1])]
BUCKETS = {
    f"aw-watcher-window_{host}": {"hostname": host, "created": f"{ps}T00:00:00Z", "type": "currentwindow", "id": f"aw-watcher-window_{host}", "client": "aw-watcher-window", "events": []},
    f"aw-watcher-afk_{host}": {"hostname": host, "created": f"{ps}T00:00:00Z", "type": "afkstatus", "id": f"aw-watcher-afk_{host}", "client": "aw-watcher-afk", "events": []},
    f"aw-watcher-web_{host}": {"hostname": host, "type": "web.tab.current", "id": f"aw-watcher-web_{host}", "client": "aw-watcher-web", "events": []},
}
def clip(e, lo, hi):
    s, t = max(ts_ns(e["timestamp"]), lo), min(ts_ns(e["timestamp"]) + int(e["duration"] * 1e9), hi)
    return (e, s, t) if s < t else None
def periods(body):
    out = []
    for p in body["timeperiods"]:
        a, b = p.split("/")
        out.append((ts_ns(a), ts_ns(b)))
    return out
def active(lo, hi):
    res = []
    for w in WINDOWS:
        c = clip(w, lo, hi)
        if not c:
            continue
        for a in AFK:
            if a["data"]["status"] != "not-afk":
                continue
            d = clip(a, lo, hi)
            if d:
                s, t = max(c[1], d[1]), min(c[2], d[2])
                if s < t:
                    res.append((w["data"]["app"], s, t, w["data"]))
    return res
def to_event(app, s, t, data):
    start = datetime.datetime.fromtimestamp(s / 1e9, datetime.timezone.utc)
    return {"timestamp": start.isoformat(timespec="microseconds").replace("+00:00", "Z"), "duration": (t - s) / 1e9, "data": {**data, "app": app}}
class Mock(BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def send(self, obj, code=200):
        raw = json.dumps(obj).encode()
        self.send_response(code); self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(raw))); self.end_headers(); self.wfile.write(raw)
    def do_GET(self):
        path = urllib.parse.urlparse(self.path).path
        if path == "/api/0/info":
            return self.send({"version": "0.13.0", "hostname": host, "running": True})
        if path == "/api/0/buckets/":
            return self.send(BUCKETS)
        if path.startswith("/api/0/buckets/") and path.endswith("/events"):
            name = path[len("/api/0/buckets/"):-len("/events")]
            if name not in BUCKETS:
                return self.send({"message": "bucket not found"}, 404)
            q = urllib.parse.parse_qs(urllib.parse.urlparse(self.path).query)
            src = {"aw-watcher-window": WINDOWS, "aw-watcher-afk": AFK, "aw-watcher-web": WEB}[BUCKETS[name]["client"]]
            lo = ts_ns(q["start"][0]) if "start" in q else 0
            hi = ts_ns(q["end"][0]) if "end" in q else 2**62
            self.send([e for e in src if clip(e, lo, hi)])
            return None
        self.send({"message": "not found"}, 404)
    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        assert self.path == "/api/0/query/", self.path
        query = body["query"][0]
        out = []
        for lo, hi in periods(body):
            act = active(lo, hi)
            if "sum_durations" in query:
                out.append({"seconds": sum(t - s for _, s, t, _ in act) / 1e9})
            elif "titles" in query:
                out.append({"titles": [to_event(c[0]["data"].get("app", ""), c[1], c[2], c[0]["data"])
                                       for c in filter(None, (clip(w, lo, hi) for w in WEB))]})
            else:
                merged, active_ = {}, []
                for app, s, t, d in act:
                    span = merged.setdefault(app, [s, t, d])  # app -> [start, end, data]
                    span[0], span[1] = min(span[0], s), max(span[1], t)
                    active_.append((app, s, t, d))
                wins = filter(None, (clip(w, lo, hi) for w in WINDOWS))
                afks = filter(None, (clip(a, lo, hi) for a in AFK))
                out.append({
                    "apps": [to_event(a, s, t, d) for a, (s, t, d) in merged.items()],
                    "active_periods": [to_event(a, s, t, d) for a, s, t, d in active_],
                    "window_groups": [to_event(c[0]["data"]["app"], c[1], c[2], c[0]["data"]) for c in wins],
                    "window_periods": [to_event("", c[1], c[2], {}) for c in wins],
                    "idle_periods": [to_event("", c[1], c[2], {}) for c in afks if c[0]["data"]["status"] == "afk"],
                    "afk_periods": [to_event("", c[1], c[2], {}) for c in afks],
                    "conflicts": [],
                })
        self.send(out)
httpd = ThreadingHTTPServer(("127.0.0.1", 0), Mock)
threading.Thread(target=httpd.serve_forever, daemon=True).start()
aw_url = f"http://127.0.0.1:{httpd.server_address[1]}"
httpd.timeout = 0.5

def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]
def git(*a):
    return subprocess.check_output(["git", "-C", str(root), *a], env=env, text=True).strip()
def archive():
    r = subprocess.run([binary, "--server", aw_url, "--host", host, "archive", "--dir", str(root / "tail"),
                        "--date", ps, "--commit", "--json"], env=env, capture_output=True, text=True)
    assert r.returncode == 0, r.stderr
    # `git commit` inherits stdout, so the JSON summary is the final line.
    return json.loads(r.stdout.strip().splitlines()[-1])
serve = None
try:
    git("init", "-q")
    git("config", "user.name", "TaiL E2E"); git("config", "user.email", "e2e@invalid")
    (root / "usage.jsonl").write_text("\n".join(json.dumps(e) for e in [
        {"t": f"{ps}T03:00:00", "in": 1000, "out": 500, "cache_read": 200, "model": "glm-5", "provider": "zhipu", "agent": "codex", "prompt": NAMES[0]},
        {"t": f"{ps}T04:00:00", "in": 3000, "out": 700, "model": "served-model", "provider": "other", "callerKeyName": "claude"},
    ]) + "\n")

    # 1. First run: structure.
    first = archive()
    assert first["dates_archived"] == [ps] and first["files_written"] >= 3 and first["committed"] and not first["pushed"], first
    tail = root / "tail"
    y, month = ps[:4], ps[:7]
    files = [tail / "schema.json", tail / f"daily/hosts/{host}/{y}/{ps}.json",
             tail / f"daily/shared/magpie/{y}/{ps}.json", tail / f"rollups/{month}.json",
             tail / f"rollups/{y}.json", tail / f"rollups/{y}.md"]
    for f in files:
        assert f.is_file(), f"missing {f}"
        if f.suffix == ".json":
            json.loads(f.read_text())
    schema = json.loads(files[0].read_text())
    assert schema["schema_version"] == 1 and host in schema["hosts"], schema
    daily = json.loads(files[1].read_text())
    shared = json.loads(files[2].read_text())
    assert daily["date"] == ps and daily["screen"]["active_seconds"] > 0, daily.get("screen")
    assert sum(a["seconds"] for a in daily["apps"]) + daily.get("apps_other_seconds", 0) > 0
    assert daily["finalized"] and daily["host"] == host
    assert any(d["name"] == "example.org" for d in daily["web_domains"]), daily["web_domains"]
    assert sum(d["seconds"] for d in daily["web_domains"]) + daily["web_other_seconds"] == daily["web_total_seconds"] > 0
    tokens = shared["tokens"]
    assert tokens["total_tokens"] == 1000 + 500 + 200 + 3000 + 700 == sum(
        m["total_tokens"] for m in tokens["models"]), tokens
    year = json.loads((tail / f"rollups/{y}.json").read_text())
    monthly = json.loads((tail / f"rollups/{month}.json").read_text())
    assert year["year"] == int(y) and year["active_days"] == 1 and year["total_tokens"] == tokens["total_tokens"], year
    assert year["total_active_seconds"] == daily["screen"]["active_seconds"]
    assert year["monthly"][0]["year_month"] == month
    assert monthly["active_days"] == 1 and monthly["total_tokens"] == tokens["total_tokens"] and monthly["hosts"][host]["days"] == 1, monthly
    report = (tail / f"rollups/{y}.md").read_text()
    assert ps in report and "glm-5" in report, report

    # 2. Zero PII anywhere under the archive tree.
    blobs = [p for p in tail.rglob("*") if p.is_file() and ".git" not in p.parts]
    assert blobs, "no archive files"
    for p in blobs:
        text = p.read_bytes().decode()
        # Schemes, paths, queries, emails and raw titles must never survive; bare hosts may.
        for needle in ("http://", "https://", "@", NAMES[0], "alice", "token=abc", "/private", "/inbox") + tuple(NAMES[1:3]):
            assert needle not in text, f"PII {needle!r} leaked into {p}"
    print(f"    archive: {len(blobs)} files scanned, 0 PII hits")

    # 3. Idempotent second run.
    commits = git("rev-list", "--count", "HEAD")
    second = archive()
    assert second["files_written"] == 0 and not second["committed"] and not second["pushed"], second
    assert second["rollups_updated"] == [], second
    assert git("rev-list", "--count", "HEAD") == commits
    assert git("status", "--porcelain", "--", "tail") == ""

    # 4. Archive-backed /api/overview/heatmap with ActivityWatch unreachable and Magpie disabled.
    dead = free_port()
    serve_env = dict(env, TAILCTL_ARCHIVE_DIR=str(tail), TAILCTL_MAGPIE_DISABLE="1")
    serve = subprocess.Popen([binary, "serve", "--listen", f"127.0.0.1:{free_port()}", "--server", f"http://127.0.0.1:{dead}"],
                             env=serve_env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    import time, urllib.request
    url = f"http://127.0.0.1:{serve.args[3].split(':')[1]}/api/overview/heatmap?date={ps}&range=year"
    data = None
    for _ in range(100):
        try:
            data = json.loads(urllib.request.urlopen(url, timeout=5).read())
            break
        except OSError:
            assert serve.poll() is None, "tailctl serve exited"
            time.sleep(0.2)
    assert data, "heatmap endpoint never answered"
    assert data["source"] == "activitywatch+tokens" and data["available"], data["source"]
    day = next(d for d in data["days"] if d["date"] == ps)
    assert day["active_seconds"] == daily["screen"]["active_seconds"] > 0, day
    assert day["token_total"] == tokens["total_tokens"] > 0, day
finally:
    if serve is not None:
        serve.terminate()
        try:
            serve.wait(5)
        except subprocess.TimeoutExpired:
            serve.kill(); serve.wait()
    httpd.shutdown(); httpd.server_close()
PY
pass "tailctl archive: structure, zero PII, idempotency, archive-backed heatmap"

echo "==> 5. Noctalia Plugin Lint Check"
NOCTALIA_PLUGIN="$HOME/nix-config/home/linux/gui/base/noctalia/plugins/desktop"
if command -v noctalia >/dev/null 2>&1 && [ -d "$NOCTALIA_PLUGIN" ]; then
  if command -v luau >/dev/null 2>&1; then
    bash scripts/test-codex-details.sh "$NOCTALIA_PLUGIN"
  fi
  noctalia plugins lint "$NOCTALIA_PLUGIN"
  pass "noctalia plugins lint (0 errors, 0 warnings)"
else
  skip "noctalia CLI or plugin directory not present"
fi

echo "ALL E2E CHECKS PASSED."
