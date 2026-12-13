"""Ask a separate question during a blocked local and SSH project turn."""
import http.server
import json
from pathlib import Path
import tempfile
import threading
from rook_fixture import run
from rook_ssh import endpoint
import time

seen = threading.Event()
requests = []

class Model(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        data = json.loads(self.rfile.read(int(self.headers['content-length'])))
        if data.get("stream"):
            user = [m["content"] for m in data["messages"] if m["role"] == "user"][-1]
            content = json.dumps(data["messages"])
            assert "DRAFT_ONLY" not in content
            assert data["model"] == "second-fixture"
            kind = "remote" if "FOREGROUND_remote" in content or "BEFORE_remote" in content else "local"
            requests.append((kind,str(user)))
            if "BEFORE_" in str(user):
                assert not data.get("tools")
                answer = "EARLY_REPLY"
            elif "SIDE_ONLY" in str(user):
                assert "FOREGROUND_" + kind in content
                assert not data.get("tools")
                answer = "SIDE_REPLY"
            elif "FOLLOW_UP" in str(user):
                assert "SIDE_ONLY" not in content and "SIDE_REPLY" not in content
                assert "MAIN_REPLY" in content
                answer = "CLEAN_CONTEXT"
                if kind == "remote":
                    seen.set()
            else:
                assert "BEFORE_" not in content and "EARLY_REPLY" not in content
                assert "FOREGROUND_" + kind in str(user)
                (root / f"{kind}-started").touch()
                for _ in range(400):
                    if (root / f"{kind}-release").exists():
                        break
                    time.sleep(.05)
                else:
                    raise RuntimeError("side answer never released the main request")
                answer = "MAIN_REPLY"
            result = {"choices": [{"index": 0, "delta": {"content": answer},
                                   "finish_reason": "stop"}],
                      "usage": {"prompt_tokens": 128, "completion_tokens": 8}}
            body = ("data: " + json.dumps(result) + "\n\ndata: [DONE]\n\n").encode()
            kind = "text/event-stream"
        else:
            body = json.dumps({"data": [], "choices": [{"message": {"role": "assistant",
                              "content": '{"action":"finish"}'}, "finish_reason": "stop"}]}).encode()
            kind = "application/json"
        self.send_response(200)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


if __name__ == "__main__":
    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Model) as model:
        threading.Thread(target=model.serve_forever, daemon=True).start()
        Path("target").mkdir(exist_ok=True)
        with tempfile.TemporaryDirectory(dir="target") as folder:
            home = Path(folder).resolve()
            root = home / "project"
            with endpoint(home) as ssh:
                run(home, model, "side_question_parallel_round_trip", seen, ssh=ssh, extra_config=f"""
[models.second]
api = "openai"
model = "second-fixture"
url = "http://127.0.0.1:{model.server_port}/v1"
context_window = 128000
parallel = 3
input_usd_per_million = 1.0
output_usd_per_million = 2.0
""")
        assert [x[0] for x in requests] == ["local"] * 4 + ["remote"] * 4
