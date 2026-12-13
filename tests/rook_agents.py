"""Delegate two tasks and cancel only the child waiting for write approval."""
import http.server
import json
from pathlib import Path
import tempfile
import threading
from rook_fixture import run

seen = threading.Event()
received = threading.Event()
root_received = threading.Event()


class Model(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        data = json.loads(self.rfile.read(int(self.headers['content-length'])))
        if data.get("stream"):
            users = [m["content"] for m in data["messages"] if m["role"] == "user"]
            key = next(k for k in ("CHILD_BETA", "CHILD_ALPHA", "ROOT_TASK") if k in str(users))
            calls = [m for m in data["messages"] if m["role"] == "tool"]
            if key == "CHILD_ALPHA" and calls:
                assert "только для первого" in str(users), users
                received.set()
            else:
                assert "только для первого" not in str(users), users
            if key == "ROOT_TASK" and calls:
                assert str(users).count("только для основного") == 1, users
                root_received.set()
            else:
                assert "только для основного" not in str(users), users
            if key == "ROOT_TASK" and not calls:
                command = ("delegate", {"tasks": ["CHILD_ALPHA", "CHILD_BETA"], "context": "none"})
            elif key == "ROOT_TASK" and len(calls) == 1:
                command = ("read_file", {"path": "missing-for-preview.txt"})
            elif key == "ROOT_TASK" and len(calls) == 2:
                command = ("read_file", {"path": "long.txt"})
            elif key == "CHILD_ALPHA" and not calls:
                command = ("write_file", {"path": "alpha.txt", "content": "approved"})
            elif key == "CHILD_BETA" and not calls:
                command = ("write_file", {"path": "notes.txt", "content": "not approved"})
            else:
                command = None
                if key == "ROOT_TASK" and "cancelled by user" in str(calls):
                    seen.set()
            if command:
                name, args = command
                delta = {"tool_calls": [{"index": 0, "id": key + str(len(calls)), "type": "function",
                                         "function": {"name": name, "arguments": json.dumps(args)}}]}
            else:
                delta = {"content": "FOLLOW_UP_DONE" if "FOLLOW_UP" in str(users) else key + "_DONE"}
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
            run(home, model, "delegated_project_round_trip", seen)
            assert received.is_set() and root_received.is_set()
            assert (home / "project" / "alpha.txt").read_text() == "approved"
            assert not (home / "project" / "notes.txt").exists()
