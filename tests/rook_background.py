"""Detached turns survive ACP disconnect and remain cancellable."""
import http.server
import json
from pathlib import Path
import subprocess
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
            import time
            remote = any(t["function"]["name"] == "ssh_workspace" for t in data["tools"])
            latest = data["messages"][-1]
            assert "DUPLICATE" not in latest["content"]
            crash = any("CRASH_BG" in str(m.get("content")) for m in data["messages"])
            if "UNCERTAIN_BG" in latest["content"]:
                args = {"command":"echo once >> uncertain.txt; sleep 4"}
                delta = {"tool_calls": [{"index":0,"id":f"call{index}","type":"function",
                         "function":{"name":"run_command","arguments":json.dumps(args)}}]}
            elif crash and "Continue the unfinished task" in latest["content"]:
                assert any(("REMOTE_DATA" if remote else "LOCAL_DATA") in str(m.get("content")) for m in data["messages"])
                if remote:
                    assert "team_tasks" in {t["function"]["name"] for t in data["tools"]}
                    assert any("checked sample" in str(m.get("content")) for m in data["messages"])
                delta = {"content": "RECOVERED_BG"}
            elif crash and remote and latest["role"] == "tool" and "REMOTE_DATA" in latest["content"]:
                args = {"action":"remember","note":"checked sample"}
                delta = {"tool_calls": [{"index":0,"id":f"call{index}","type":"function",
                         "function":{"name":"team_tasks","arguments":json.dumps(args)}}]}
            elif latest["role"] == "tool":
                expected = "checked sample" if crash and remote else ("REMOTE_DATA" if remote else "LOCAL_DATA")
                assert expected in latest["content"], latest
                if crash:
                    (home / f"ready-{str(remote).lower()}").touch()
                    for _ in range(500):
                        if (home / f"killed-{str(remote).lower()}").exists():
                            return
                        time.sleep(.05)
                    raise AssertionError("fixture daemon still running")
                delta = {"content": "BACKGROUND_REPLY"}
                if remote:
                    seen.set()
            else:
                cancel = "CANCEL_BG" in latest["content"]
                path = home / (("cancel-" if cancel else "release-") + str(remote).lower())
                for _ in range(500):
                    if path.exists():
                        break
                    time.sleep(0.05)
                assert path.exists()
                if cancel:
                    return
                assert "START_BG" in latest["content"] or (crash and "CRASH_BG" in latest["content"]), latest
                name, args = ("ssh_workspace", {"operation":"read","path":"sample.txt"}) if remote else ("read_file", {"path":"sample.txt"})
                delta = {"tool_calls": [{"index":0,"id":f"call{index}","type":"function",
                         "function":{"name":name,"arguments":json.dumps(args)}}]}
            command = "tool_calls" in delta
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
            with endpoint(home) as ssh:
                subprocess.run([ssh, "fixture.invalid", "echo REMOTE_DATA > /srv/test/sample.txt"], check=True)
                run(home, model, "background_restart", seen, ssh=ssh,
                    prepare=lambda project: (project / "sample.txt").write_text("LOCAL_DATA"))
