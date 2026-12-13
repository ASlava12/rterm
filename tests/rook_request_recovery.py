"""Lose the initial project reply and audit the effect across a process restart."""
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
            remote, stage = divmod(index, 6)
            name = "ssh" if remote else "local"
            assert ("ssh_workspace" in {t["function"]["name"] for t in data["tools"]}) == bool(remote)
            content = json.dumps(data["messages"][-1])
            reason = "stop"
            if stage == 0:
                assert "Write ONCE" in content
                snapshots = list((home / "snapshots").glob("request-*.json"))
                assert len(snapshots) == 1
                assert json.loads(snapshots[0].read_text())["goal"] == "Write ONCE to proof.txt"
            if stage in (0, 2, 3):
                if stage == 2:
                    assert "Recovery audit only" in content and "Write ONCE" in content
                if stage == 3:
                    assert "read-only mode" in content
                op = "read" if stage == 3 else "write"
                tool = "ssh_workspace" if remote else op + "_file"
                args = {"path": "forbidden.txt" if stage == 2 else "proof.txt"}
                if remote:
                    args["operation"] = op
                if op == "write":
                    args["content"] = "ONCE"
                delta = {"tool_calls": [{"index": 0, "id": f"tool{index}", "type": "function",
                                         "function": {"name": tool, "arguments": json.dumps(args)}}]}
                reason = "tool_calls"
            elif stage == 1:
                (home / f"received-{name}").touch()
                delta = {"content": "written"}
            elif stage == 4:
                assert "ONCE" in content
                delta = {"content": "proof exists"}
            else:
                assert "Final check" in content
                if remote:
                    seen.set()
                delta = {"content": "confirmed"}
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
                run(home, model, "interrupted_request_round_trip", seen, ssh=ssh)
                assert (home / "project" / "proof.txt").read_text() == "ONCE"
                assert not (home / "project" / "forbidden.txt").exists()
                assert output(ssh, "fixture.invalid", "test ! -e /srv/test/forbidden.txt && cat /srv/test/proof.txt").strip() == "ONCE"
                assert Model.step == 12
