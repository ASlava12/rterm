"""Reorder two follow-ups while the first ACP prompt is still active."""
import http.server
import json
from pathlib import Path
import tempfile
import threading
from rook_fixture import run

seen = threading.Event()
requests = []

class Model(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        data = json.loads(self.rfile.read(int(self.headers['content-length'])))
        if data.get("stream"):
            user = [m["content"] for m in data["messages"] if m["role"] == "user"][-1]
            requests.append(str(user))
            index = len(requests)
            if index == 3:
                seen.set()
            result = {"choices": [{"index": 0, "delta": {"content": f"reply-{index}"},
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
            run(Path(folder).resolve(), model, "edited_queue_round_trip", seen)
        assert len(requests) == 3
        for index, tag in enumerate(["QUEUE_FIRST", "QUEUE_EDITED", "QUEUE_LAST"]):
            assert tag in requests[index]
            assert ("SNAPSHOT_97" in requests[index]) == (index == 1)
        assert "QUEUE_ORIGINAL" not in str(requests) and "DRAFT_ONLY" not in str(requests)
