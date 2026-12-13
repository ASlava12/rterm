"""Send a real browser prompt to a local ACP session with a scripted provider."""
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
            remote, index = divmod(Model.step, 4)
            Model.step += 1
            assert "LOCAL_DRAFT" not in json.dumps(data["messages"])
            assert ("ssh_workspace" in {t["function"]["name"] for t in data["tools"]}) == bool(remote)
            command = index in (1, 3)
            if command:
                assert ("MOBILE_MESSAGE" if index == 1 else "STOP_ME") in str(data["messages"][-1])
                args = {"path": "browser.txt", "content": "not approved"}
                if remote:
                    args["operation"] = "write"
                if index == 3 and remote:
                    seen.set()
                delta = {"tool_calls": [{"index": 0, "id": "browser", "type": "function",
                                         "function": {"name": "ssh_workspace" if remote else "write_file", "arguments": json.dumps(args)}}]}
            else:
                if index == 0:
                    assert "START_BROWSER" in str(data["messages"][-1])
                    delta = {"content": "READY_BROWSER <script>throw 1</script>"}
                else:
                    assert index == 2
                    delta = {"content": "END_BROWSER"}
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
                run(home, model, "companion_round_trip", seen, ssh=ssh)
                assert Model.step == 8
                output(ssh, "fixture.invalid", "test ! -e /srv/test/browser.txt")
            assert not (home / "project" / "browser.txt").exists()
