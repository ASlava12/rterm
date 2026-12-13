"""Interrupted plan recovery over real ACP connections with a loopback model and an isolated SSH server."""
import http.server
import json
from pathlib import Path
import tempfile
import threading
from rook_fixture import run
from rook_ssh import endpoint, output

seen = threading.Event()


class Model(http.server.BaseHTTPRequestHandler):
    step = 0

    def do_POST(self):
        data = json.loads(self.rfile.read(int(self.headers['content-length'])))
        if data.get("stream"):
            index = Model.step
            Model.step += 1
            tools = {t["function"]["name"] for t in data.get("tools", [])}
            remote = index >= 8
            assert ("ssh_workspace" in tools) == remote, (index, tools)
            content = json.dumps(data["messages"][-1])
            reason = "stop"
            stage = index % 8
            value = "REMOTE_VERIFIED" if remote else "LOCAL_VERIFIED"
            if stage in (2, 4, 5):
                if stage == 2:
                    assert "Approved plan step 2/3" in content
                elif stage == 4:
                    assert "Recovery audit only" in content and "Interrupted step: write-proof" in content
                else:
                    assert "read-only mode" in content, content[:300]
                op = "read" if stage == 5 else "write"
                name = "ssh_workspace" if remote else op + "_file"
                args = {"path": "forbidden.txt" if stage == 4 else "proof.txt"}
                if remote:
                    args["operation"] = op
                if op == "write":
                    args["content"] = value
                delta = {"tool_calls": [{"index": 0, "id": f"tool{index}", "type": "function",
                                         "function": {"name": name, "arguments": json.dumps(args)}}]}
                reason = "tool_calls"
            elif stage == 0:
                assert "Plan only" in content
                delta = {"content": '["first","write-proof","verify"]'}
            elif stage == 1:
                assert "Approved plan step 1/3" in content
                delta = {"content": "confirmed first\n[STEP_OK]"}
            elif stage == 3:
                (home / ("ready-ssh" if remote else "ready-local")).touch()
                delta = {"content": "proof created\n[STEP_OK]"}
            elif stage == 6:
                assert value in content, content[:300]
                delta = {"content": "proof exists"}
            else:
                assert "Approved plan step 3/3" in content and "Current step: verify" in content
                if remote:
                    seen.set()
                delta = {"content": "verified\n[STEP_OK]"}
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
                run(home, model, "interrupted_plan_round_trip", seen, ssh=ssh)
                assert (home / "project" / "proof.txt").read_text() == "LOCAL_VERIFIED"
                assert not (home / "project" / "forbidden.txt").exists()
                assert output(ssh, "fixture.invalid", "test ! -e /srv/test/forbidden.txt && cat /srv/test/proof.txt").strip() == "REMOTE_VERIFIED"
                assert Model.step == 16
