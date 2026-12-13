"""Insert through the real Rook adapter into Vim and nano over disposable SSH."""
import http.server
import json
from pathlib import Path
import subprocess
import tempfile
import threading

from rook_fixture import run
from rook_ssh import endpoint, output

seen = threading.Event()
text = "Первая строка\n\n  Вторая строка\nТретья строка"
events = []


class Model(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        data = json.loads(self.rfile.read(int(self.headers["content-length"])))
        messages = "\n".join(str(m["content"]) for m in data["messages"])
        assert "EDITOR_CHECK" in messages
        editor, _ = json.JSONDecoder().raw_decode(messages.split('"editor":', 1)[1])
        assert editor == {"multiline": True, "state": "buffer"}, editor
        if "editor_insertion_visible" in messages:
            result, _ = json.JSONDecoder().raw_decode(messages.split('"lastResult":', 1)[1])
            assert result["visibleOutput"] == text
            events.append(result["application"])
            answer = dict(tool="finish", outcome="verified", evidence="Третья строка", message="CHECKED")
            seen.set()
        else:
            answer = dict(tool="type_text", text=text)
        message = {"role": "assistant", "content": json.dumps(answer, ensure_ascii=False)}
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
                output(ssh, "fixture.invalid", "apk add --no-cache nano vim")
                run(home, model, "ssh_editor_multiline", seen, ssh=ssh)
                assert events == ["Vim", "nano"], events
                for app in events:
                    saved = subprocess.check_output([ssh, "fixture.invalid", f"cat /tmp/{app}.txt"])
                    assert saved == (text + "\n").encode(), (app, saved)
