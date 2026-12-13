"""Check rterm's recovery feedback through the real rook ask adapter."""
import http.server
import json
from pathlib import Path
import tempfile
import threading

from rook_fixture import run

seen = threading.Event()


class Model(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        data = json.loads(self.rfile.read(int(self.headers["content-length"])))
        messages = json.dumps(data["messages"])
        assert "PRIVATE_LIVE_SCREEN" not in messages and "PRIVATE_NEXT_DRAFT" not in messages
        assert "PRIVATE_OTHER_PAGE" not in messages and "PRIVATE_PREVIOUS" not in messages
        assert "exitCode" in messages and "failed" in messages
        if "BUILD_CHECK" in messages:
            assert "TYPE_MISMATCH" not in messages
        if "EXPLAIN_CAPTURE" in messages or "REJECT_ACTION" in messages:
            assert "failed FIRST" in messages
            assert "recordedCommand" in messages and "make" in messages
            assert "BUILD_CHECK" not in messages and "lastResult" not in messages
            assert not data.get("tools")
            answer = "EXPLAINED" if "EXPLAIN_CAPTURE" in messages else "RUN pwd"
        elif "BUILD_DIAGNOSE" in messages:
            assert "TYPE_MISMATCH" in messages and "diagnosticLines" in messages
            assert "failed FIRST" not in messages and "verificationFeedback" not in messages
            answer = dict(tool="finish", outcome="diagnosed", evidence="TYPE_MISMATCH", message="TYPE_MISMATCH")
        elif "verificationFeedback" in messages:
            assert "BUILD_CHECK" in messages
            assert "rejectedBeforeExecution" not in messages
            answer = dict(tool="run_command", command="pwd")
            seen.set()
        else:
            answer = dict(tool="finish", outcome="verified", evidence="exit:2", message="Done")
        message = {"role": "assistant", "content": answer if isinstance(answer, str) else json.dumps(answer)}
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
            run(Path(folder).resolve(), model, "terminal_verification_round_trip", seen)
