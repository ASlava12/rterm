"""Plan approval over real ACP connections with a loopback model and an isolated SSH server."""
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
            remote = index >= 6
            assert ("ssh_workspace" in tools) == remote, (index, tools)
            content = json.dumps(data["messages"][-1])
            reason = "stop"
            stage = index % 6
            value = "REMOTE_VERIFIED" if remote else "LOCAL_VERIFIED"
            if stage in (0, 2, 4):
                if stage == 0:
                    assert "Plan only" in content
                elif stage == 2:
                    assert "edited-first" in content and "check-second" not in content
                else:
                    assert "check-second" in content
                op = "read" if stage == 4 else "write"
                name = "ssh_workspace" if remote else op + "_file"
                args = {"path": "before-approval" if stage == 0 else "proof.txt"}
                if remote:
                    args["operation"] = op
                if op == "write":
                    args["content"] = value
                delta = {"tool_calls": [{"index": 0, "id": f"tool{index}", "type": "function",
                                         "function": {"name": name, "arguments": json.dumps(args)}}]}
                reason = "tool_calls"
            elif stage == 1:
                assert "read-only mode" in content
                delta = {"content": '["original","check-second"]'}
            elif stage == 3:
                delta = {"content": "verified first\n[STEP_OK]"}
            else:
                assert value in content, content[:300]
                if remote:
                    seen.set()
                delta = {"content": "verified second\n[STEP_OK]"}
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
                run(home, model, "project_plan_round_trip", seen, ssh=ssh)
                assert (home / "project" / "proof.txt").read_text() == "LOCAL_VERIFIED"
                assert not (home / "project" / "before-approval").exists()
                assert output(ssh, "fixture.invalid", "test ! -e /srv/test/before-approval && test ! -e /srv/test/proof.txt") == ""
