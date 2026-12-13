"""Background job ownership, reconnect, live output and individual stop in rterm."""
import http.server
import json
import subprocess
from pathlib import Path
import tempfile
import threading
import time
from rook_fixture import run

seen = threading.Event()


class Model(http.server.BaseHTTPRequestHandler):
    step = 0

    def do_POST(self):
        data = json.loads(self.rfile.read(int(self.headers['content-length'])))
        if data.get("stream"):
            index = Model.step
            Model.step += 1
            if index < 2:
                label = ("first", "second")[index]
                args = {"command": f"i=0; while [ $i -lt 100 ]; do echo {label}; i=$((i+1)); sleep 0.4; done",
                        "background": True}
                delta = {"tool_calls": [{"index": 0, "id": f"job{index}", "type": "function",
                                         "function": {"name": "run_command", "arguments": json.dumps(args)}}]}
                reason = "tool_calls"
            elif index == 4:
                delta = {"tool_calls": [{"index": 0, "id": "list", "type": "function",
                                         "function": {"name": "job", "arguments": "{}"}}]}
                reason = "tool_calls"
            else:
                if index == 5:
                    result = data["messages"][-1]["content"]
                    assert "running for" in result and "exit " in result, result
                    seen.set()
                delta = {"content": {2: "jobs-ready", 3: "new-session", 5: "still-running"}[index]}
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
            rook, env = run(home, model, "background_jobs_round_trip", seen)
            session = (home / "owner").read_text()
            # daemon stop acknowledges the drain before the store lock is released.
            for _ in range(60):
                proc = subprocess.run([rook, "session", "recovery", session], cwd=home / "project",
                                      env=env, text=True, capture_output=True, timeout=10)
                if proc.returncode == 0 or "already open" not in proc.stderr:
                    break
                time.sleep(.2)
            assert proc.returncode == 0, proc.stderr
            state = json.loads(proc.stdout)
            assert state and not state[0]["background"] and not state[0]["unknown"], state
