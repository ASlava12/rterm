"""Check silent command exit reporting over a disposable interactive SSH connection."""
import http.server
import json
from pathlib import Path
import tempfile
import threading

from rook_fixture import run
from rook_ssh import endpoint, output

seen = threading.Event()
codes = []


class Model(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        data = json.loads(self.rfile.read(int(self.headers["content-length"])))
        messages = "\n".join(str(m["content"]) for m in data["messages"])
        assert "CHECK_SILENT" in messages
        result, _ = json.JSONDecoder().raw_decode(messages.split('"lastResult":', 1)[1])
        code = result["exitCode"]
        evidence = f"exit:{code}"
        if result["command"].startswith("cat "):
            assert code == 1 and "line 80" in result["visibleOutput"]
            assert "PRIVATE_NEIGHBOUR" not in messages and "ROOT_CAUSE" not in result["visibleOutput"]
            if result["command"].endswith("-shared"):
                assert result["diagnosticLines"] == ["error: ROOT_CAUSE"]
                evidence = "ROOT_CAUSE"
            else:
                assert "ROOT_CAUSE" not in messages and "diagnosticLines" not in result
        elif code == 127:
            assert "kubectl" in result["visibleOutput"] and "printf" not in result["visibleOutput"]
        else:
            assert result["visibleOutput"] == ""
        if not result["command"].startswith("cat "):
            assert code == {"true": 0, "false": 1, "kubectl get pods -A": 127}[result["command"]]
        codes.append(code)
        seen.set()
        answer = dict(tool="finish", outcome="diagnosed" if code else "verified",
                      evidence=evidence, message="CHECKED")
        message = {"role": "assistant", "content": json.dumps(answer)}
        result = {"choices": [{"index": 0, "delta" if data.get("stream") else "message": message,
                                "finish_reason": "stop"}],
                  "usage": {"prompt_tokens": 128, "completion_tokens": 8}}
        kind, body = "application/json", json.dumps(result)
        if data.get("stream"):
            kind, body = "text/event-stream", f"data: {body}\n\ndata: [DONE]\n\n"
        self.send_response(200)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body.encode())))
        self.end_headers()
        self.wfile.write(body.encode())


if __name__ == "__main__":
    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Model) as model:
        threading.Thread(target=model.serve_forever, daemon=True).start()
        Path("target").mkdir(exist_ok=True)
        with tempfile.TemporaryDirectory(dir="target") as folder:
            home = Path(folder).resolve()
            with endpoint(home) as ssh:
                output(ssh, "fixture.invalid", "apk add --no-cache bash zsh")
                output(ssh, "fixture.invalid",
                       "(echo 'error: ROOT_CAUSE'; echo PRIVATE_NEIGHBOUR; "
                       "for n in $(seq 80); do echo line $n; done) >/tmp/build.log")
                run(home, model, "ssh_one_command_status", seen, ssh=ssh)
                assert codes == [1, 0, 127, 1, 1] * 3, codes
