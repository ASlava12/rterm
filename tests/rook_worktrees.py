"""Independent ACP project chats in a disposable local repository."""
import http.server
import json
from pathlib import Path
import tempfile
import threading
from rook_fixture import run

seen = threading.Event()
barrier = threading.Barrier(2)


class Model(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        data = json.loads(self.rfile.read(int(self.headers['content-length'])))
        if data.get("stream"):
            users = [m["content"] for m in data["messages"] if m["role"] == "user"]
            key = next(k for k in ("ALPHA", "BETA") if "WORK_" + k in str(users))
            calls = [m for m in data["messages"] if m["role"] == "tool"]
            if not calls:
                barrier.wait(timeout=12)
                command = ("write_file", {"path": "note.txt", "content": key})
            else:
                command = None
                seen.set()
            if command:
                name, args = command
                delta = {"tool_calls": [{"index": 0, "id": key, "type": "function",
                                         "function": {"name": name, "arguments": json.dumps(args)}}]}
            else:
                delta = {"content": key + "_DONE"}
            result = {"choices": [{"index": 0, "delta": delta,
                                   "finish_reason": "tool_calls" if command else "stop"}],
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
            run(home, model, "parallel_worktree_round_trip", seen)
            assert not (home / "project" / "note.txt").exists()
