"""Rewind SSH edits over real ACP connections with a loopback model and an isolated SSH server."""
import http.server
import json
from pathlib import Path
import tempfile
import threading
import sys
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
            if index in (0, 2, 3, 5):
                if index == 5:
                    args = {"operation": "run", "command": "printf result > generated"}
                else:
                    args = {"operation": "write", "path": "note", "content": {0: "base", 2: "one", 3: "two"}[index]}
                delta = {"tool_calls": [{"index": 0, "id": f"test{index}", "type": "function",
                                         "function": {"name": "ssh_workspace", "arguments": json.dumps(args)}}]}
                reason = "tool_calls"
            else:
                seen.set()
                delta = {"content": "done"}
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
                real = ssh.with_name("real-ssh")
                ssh.rename(real)
                ssh.write_text(f"""#!{sys.executable}
import json, subprocess, sys
from pathlib import Path
here = Path(__file__).parent
if sys.argv[1] != "-T":
    sys.exit(subprocess.call([here / "real-ssh", *sys.argv[1:]]))
payload = sys.stdin.buffer.read()
proc = subprocess.run([here / "real-ssh", *sys.argv[1:]], input=payload, stdout=subprocess.PIPE)
flag = here / "lose-reply"
if json.loads(payload)["operation"] == "undo":
    with (here / "undos").open("a") as out:
        print(json.loads(payload)["control"]["call"], file=out)
    if flag.exists() and proc.returncode == 0:
        if flag.read_bytes() == b"skip":
            flag.write_bytes(b"")
        else:
            flag.unlink()
            sys.exit(255)
sys.stdout.buffer.write(proc.stdout)
sys.exit(proc.returncode)
""")
                ssh.chmod(0o700)
                run(home, model, "remote_rewind_round_trip", seen, ssh=ssh)
                assert Model.step == 7
                calls = (home / "undos").read_text().splitlines()
                assert len(calls) == len(set(calls)) == 4, calls
                assert output(ssh, "fixture.invalid", "test ! -e /srv/test/note") == ""
