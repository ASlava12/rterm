"""Use the real Rook command checker, a test model, and a disposable SSH host."""
import http.server
import json
from pathlib import Path
import shlex
import subprocess
import tempfile
import threading

from rook_fixture import run
from rook_ssh import endpoint, output

seen = threading.Event()
answers = [
    dict(tool="run_command", command="test -d /"),
    dict(tool="run_command", command="cat /tmp/build.log /tmp/missing"),
    dict(tool="run_command", command="vim"),
    dict(tool="type_text", text="фоновая заметка"),
    dict(tool="finish", outcome="verified", evidence="фоновая заметка", message="VERIFIED"),
]


class Model(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        data = json.loads(self.rfile.read(int(self.headers["content-length"])))
        messages = json.dumps(data["messages"], ensure_ascii=False)
        assert "OTHER" not in messages and "%0" in messages, messages[-800:]
        assert "PRIVATE_NEIGHBOUR" not in messages
        expanded = "ACTIVE_EXPANDED" in messages
        if len(answers) == 3 or expanded:
            assert "EARLY_FAILURE" in messages and "diagnosticLines" in messages, messages[-1200:]
        else:
            assert "EARLY_FAILURE" not in messages
        if expanded or "ACTIVE_VISIBLE" in messages:
            answer = dict(tool="finish", outcome="diagnosed", message="DIAGNOSED",
                          evidence="EARLY_FAILURE" if expanded else "exit:1")
        else:
            assert "PIN_VIM" in messages
            answer = answers.pop(0)
        if not answers:
            seen.set()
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


def refused_writes(ssh):
    mux = "tmux -L rterm-background-sh "
    token = output(ssh, "fixture.invalid", mux + "show-options -gv @rterm_instance")
    script = Path("crates/rterm-render/src/rook/tmux_bridge.sh").read_text()
    command = f"exec sh -c {shlex.quote(script)} rterm background-sh 0 {token}"
    def select(origin, target, key=token):
        cmd = f"exec sh -c {shlex.quote(script)} rterm background-sh {target} {key}"
        result = subprocess.run([ssh, "-T", "fixture.invalid", cmd],
                                input=f"select {origin}\n", text=True,
                                capture_output=True, timeout=8)
        return result.stdout.strip()

    def active():
        return output(ssh, "fixture.invalid", mux + "display-message -pt '=background-sh:' '#{pane_id}'")

    assert active() == "%0"
    other = output(ssh, "fixture.invalid", mux + "new-window -dP -F '#{pane_id}'")[1:]
    def history(expected, key=token):
        cmd = f"exec sh -c {shlex.quote(script)} rterm background-sh {other} {key}"
        response = subprocess.run([ssh, "-T", "fixture.invalid", cmd],
                                  input=f"history {expected}\n", text=True,
                                  capture_output=True, timeout=8)
        return response.stdout

    tag = "rt0123456789abcdef"
    def emit():
        line = f"printf 'BEFORE\\n[{tag}]\\nerror: sample\\n[{tag}:2]\\nAFTER\\n'"
        output(ssh, "fixture.invalid", mux + f"send-keys -t %{other} {shlex.quote(line)} Enter && sleep 0.2")

    emit()
    header, body = history(f"{tag}:2").split("\n", 1)
    assert header == f"{len(body)} {token} %{other}"
    assert body == f"[{tag}]\nerror: sample\n[{tag}:2]"
    assert history(f"{tag}:2", "stale") == ""
    assert history(f"{tag}:3") == ""
    assert history("rt0000000000000000:2") == ""
    output(ssh, "fixture.invalid", mux + f"copy-mode -t %{other}")
    assert history(f"{tag}:2") == ""
    output(ssh, "fixture.invalid", mux + f"send-keys -t %{other} -X cancel")
    output(ssh, "fixture.invalid", mux + f"setw -t %{other} synchronize-panes on")
    assert history(f"{tag}:2") == ""
    output(ssh, "fixture.invalid", mux + f"setw -t %{other} synchronize-panes off")
    emit()
    assert history(f"{tag}:2") == ""

    assert select(1, other) == "refused" and active() == "%0"
    assert select(0, other, "stale") == "refused" and active() == "%0"
    assert select(0, other) == "selected" and active() == "%" + other
    assert select(other, 0) == "selected" and active() == "%0"
    output(ssh, "fixture.invalid", mux + "kill-pane -t %" + other)
    assert select(0, other) != "selected" and active() == "%0"
    for change in ["send-keys -t %0 i CHANGED Escape",
                   "setw -t %0 synchronize-panes on",
                   "set-option -g @rterm_instance replaced"]:
        with subprocess.Popen([ssh, "-T", "fixture.invalid", command],
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE) as pipe:
            pipe.stdin.write(b"read\n")
            pipe.stdin.flush()
            header = pipe.stdout.readline().split()
            assert header[1:4] == [token.encode(), b"%0", b"ok"], header
            assert "фоновая заметка".encode() in pipe.stdout.read(int(header[0])) or change.startswith("set")
            output(ssh, "fixture.invalid", mux + change + " && sleep 0.2")
            ack, _ = pipe.communicate(b"write 69 42 41 44 1b\n", timeout=5)
            assert b"sent" not in ack and pipe.returncode != 0, (ack, change)
            if "synchronize" in change:
                output(ssh, "fixture.invalid", mux + "setw -t %0 synchronize-panes off")
            for pane in (0, 1):
                assert "BAD" not in output(ssh, "fixture.invalid", mux + f"capture-pane -pt %{pane}")


if __name__ == "__main__":
    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Model) as model:
        threading.Thread(target=model.serve_forever, daemon=True).start()
        Path("target").mkdir(exist_ok=True)
        with tempfile.TemporaryDirectory(dir="target") as folder:
            home = Path(folder).resolve()
            with endpoint(home) as ssh:
                output(ssh, "fixture.invalid", "apk add --no-cache tmux vim")
                output(ssh, "fixture.invalid",
                       "(echo 'error: EARLY_FAILURE'; echo PRIVATE_NEIGHBOUR; "
                       "for n in $(seq 80); do echo line $n; done) >/tmp/build.log")
                run(home, model, "pinned_background_vim", seen, ssh=ssh)
                def capture(i):
                    return output(ssh, "fixture.invalid",
                                  f"tmux -L rterm-background-sh capture-pane -pt %{i}")
                left, right = capture(0), capture(1)
                assert "фоновая заметка" in left and "OTHER" not in left, left
                assert "OTHER" in right and "фоновая заметка" not in right, right
                refused_writes(ssh)
