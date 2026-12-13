"""Two independent MCP approvals per file through Rook and disposable OpenSSH."""
import http.server
import json
import os
from pathlib import Path
import subprocess
import tempfile
import threading

from rook_fixture import run
from rook_ssh import endpoint

seen = threading.Event()
fixtures = Path(__file__).parent / "fixtures"
lua = (fixtures / "count.lua").read_text()
events = (fixtures / "events.log.txt").read_text()
lines = "OLD DENIED\n" + "PRIVATE\n" * 99994 + events


class Model(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        data = json.loads(self.rfile.read(int(self.headers["content-length"])))
        messages = json.dumps(data["messages"])
        assert "LOG_TEST" in messages
        assert all(term not in messages for term in ("PRIVATE", "OLD", "private.log", "fixture.invalid"))
        assert {t["function"]["name"] for t in data["tools"]} == {
            "read_log_file", "search_logs", "aggregate_logs", "watch_logs", "analyze_logs"}
        step = sum(m["role"] == "tool" for m in data["messages"])
        message = {"role": "assistant", "content": "DONE"}
        if step < 2:
            name, args = [("search_logs", {"query": "DENIED"}), ("analyze_logs", {"code": lua})][step]
            args["last"] = 100000
            message.update(content="", tool_calls=[dict(index=0, type="function", id=f"call{step}",
                           function=dict(name=name, arguments=json.dumps(args)))])
        else:
            assert "denied=2 errors=2" in messages
            seen.set()
        result = {"choices": [{"index": 0, "delta" if data.get("stream") else "message": message,
                                "finish_reason": "tool_calls" if step < 2 else "stop"}],
                  "usage": {"prompt_tokens": 128, "completion_tokens": 8}}
        kind, body = "application/json", json.dumps(result)
        if data.get("stream"):
            kind, body = "text/event-stream", f"data: {body}\n\ndata: [DONE]\n\n"
        self.send_response(200)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body.encode())))
        self.end_headers()
        self.wfile.write(body.encode())


if __name__ == "__main__":
    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Model) as model:
        threading.Thread(target=model.serve_forever, daemon=True).start()
        with tempfile.TemporaryDirectory(dir="target") as folder:
            home = Path(folder).resolve()
            with endpoint(home) as ssh:
                subprocess.run([ssh, "fixture.invalid", "cat >/tmp/private.log"], input=lines.encode(), check=True)
                os.environ["PATH"] = str(home) + os.pathsep + os.environ["PATH"]
                run(home, model, "log_mcp_fixture", seen, ssh=ssh,
                    prepare=lambda project: (project / "private file.log").write_text(lines))
