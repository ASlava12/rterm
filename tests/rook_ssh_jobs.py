"""Background commands over real ACP connections with a loopback model and an isolated SSH server."""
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
            reason = "stop"
            if index in (0, 3):
                args = {"operation": "run", "command": "echo ready; echo changed > change; sleep 40",
                        "background": True}
                if index == 3:
                    args["command"] = "sleep 3; echo failed-step >&2; exit 29"
                delta = {"tool_calls": [{"index": 0, "id": "test", "type": "function",
                                         "function": {"name": "ssh_workspace", "arguments": json.dumps(args)}}]}
                reason = "tool_calls"
            else:
                if index == 1:
                    message = data["messages"][-1]["content"]
                    assert "running" in message, message
                    seen.set()
                delta = {"content": "started" if index == 1 else "other"}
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
                ssh.write_text(ssh.read_text().replace("#!/bin/sh\n", '#!/bin/sh\n[ ! -e "$(dirname "$0")/offline" ] || exit 255\n'))
                run(home, model, "remote_jobs_round_trip", seen, ssh=ssh)
                assert Model.step == 5
                assert output(ssh, "fixture.invalid", "test ! -e /srv/test/change") == ""
