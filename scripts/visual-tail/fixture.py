"""An in-memory ActivityWatch endpoint used by both real TaiL frontends."""

import json
from datetime import datetime, timedelta, timezone
from http.server import BaseHTTPRequestHandler
from urllib.parse import urlsplit

HOST = "tail-fixture"
BUCKETS = {
    f"aw-watcher-{name}_{HOST}": {"hostname": HOST, "type": kind}
    for name, kind in [
        ("window", "currentwindow"),
        ("afk", "afkstatus"),
        ("web", "web.tab.current"),
    ]
}


def events():
    end = datetime.now(timezone.utc)
    result = []
    for name, seconds in [("Tern", 3600), ("Canvas", 2400), ("ForgeLab", 1200), ("Notes", 600)]:
        end -= timedelta(seconds=seconds)
        result.append(
            {
                "timestamp": end.isoformat(),
                "duration": seconds,
                "data": {"app": name, "title": f"{name} · 示例文档"},
            }
        )
    return result


class ActivityWatch(BaseHTTPRequestHandler):
    def reply(self, data):
        raw = json.dumps(data).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(raw)))
        self.end_headers()
        self.wfile.write(raw)

    def do_GET(self):
        path = urlsplit(self.path).path
        if path == "/api/0/info":
            self.reply({"hostname": HOST, "version": "visual-fixture"})
        elif path == "/api/0/buckets/":
            self.reply(BUCKETS)
        elif path.endswith("/events") and path.split("/")[-2] in BUCKETS:
            rows = events()
            if "watcher-afk" in path:
                rows = [dict(rows[-1], duration=7800, data={"status": "not-afk"})]
            elif "watcher-web" in path:
                rows = [
                    dict(rows[0], data={"title": "示例文档", "url": "https://docs.example.test/"})
                ]
            self.reply(
                rows[:1] if "limit=1&" in self.path or self.path.endswith("limit=1") else rows
            )
        else:
            self.send_error(404)

    def do_POST(self):
        if urlsplit(self.path).path != "/api/0/query/":
            return self.send_error(404)
        request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        query = request["query"][0]
        rows = events()
        if '"titles"' in query:
            result = {"titles": [row for row in rows if f'"{row["data"]["app"]}"' in query]}
        elif '"apps"' in query:
            self.server.summaries += 1
            result = {
                "apps": rows,
                "window_groups": rows,
                "active_periods": rows,
                "window_periods": rows,
                "idle_periods": [],
                "afk_periods": rows,
                "conflicts": [],
            }
        else:
            result = {"seconds": 7800}
        self.reply([result] * len(request["timeperiods"]))
