"""Session model selection over real ACP connections with a loopback model and an isolated SSH server."""
import http.server
import json
from pathlib import Path
import tempfile
import threading
from rook_fixture import run
from rook_ssh import endpoint

seen = threading.Event()


class Model(http.server.BaseHTTPRequestHandler):
    step = 0

    def do_POST(self):
        data = json.loads(self.rfile.read(int(self.headers['content-length'])))
        if data.get("stream"):
            index = Model.step
            Model.step += 1
            assert data["model"] == ["alternative","fixture","alternative"][index % 3]
            if index == 5:
                seen.set()
            delta = {"content": "reply " + data["model"]}
            reason = "stop"
            result = {"choices": [{"index": 0, "delta": delta, "finish_reason": reason}],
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
            with endpoint(home) as ssh:
                run(home, model, "project_models_round_trip", seen, ssh=ssh, extra_config=f"""
[models.other]
api = "openai"
model = "alternative"
url = "http://127.0.0.1:{model.server_port}/v1"
context_window = 128000
parallel = 3
""")
                assert Model.step == 6
