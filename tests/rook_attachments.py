"""Run from rterm with a built sibling rook and rookd. No external service."""
import http.server
import json
from pathlib import Path
import tempfile
import threading
from rook_fixture import run

seen = threading.Event()


class Model(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        data = json.loads(self.rfile.read(int(self.headers['content-length'])))
        if data.get("stream"):
            user = [m["content"] for m in data["messages"] if m["role"] == "user"][-1]
            if "review-792" in str(user):
                assert "проверь изменение" in str(user)
                assert "unselected-123" not in str(user)
                assert "changed-after-selection" not in str(user)
                assert "review.txt" in str(user)
                assert "Review the attached snapshots" in str(user)
            else:
                assert isinstance(user, list)
                text = "".join(b["text"] for b in user if b["type"] == "text")
                images = [b["image_url"]["url"] for b in user if b["type"] == "image_url"]
                assert "original-937" in text and "replacement-836" not in text
                assert "check attached files" in text and "проба.txt" in text
                assert "/проба.txt" not in text
                assert len(images) == 1 and images[0].startswith("data:image/png;base64,iVBOR")
            seen.set()
            result = {"choices": [{"index": 0, "delta": {"content": "attachments-ok"},
                                   "finish_reason": "stop"}]}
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
            run(Path(folder).resolve(), model, "project_attachment_round_trip", seen)
        seen.clear()
        with tempfile.TemporaryDirectory(dir="target") as folder:
            run(Path(folder).resolve(), model, "git_review_round_trip", seen)
