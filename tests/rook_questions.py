"""Answer a structured question batch within a local and SSH turn."""
import http.server
import json
from pathlib import Path
import tempfile
import threading
from rook_fixture import run
from rook_ssh import endpoint

seen = threading.Event()
requests = []

class Model(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        data = json.loads(self.rfile.read(int(self.headers['content-length'])))
        if data.get("stream"):
            index = len(requests)
            requests.append(index)
            content = json.dumps(data["messages"], ensure_ascii=False)
            assert "DRAFT_ONLY" not in content
            if index in (0, 2):
                tools = {t["function"]["name"] for t in data["tools"]}
                assert "ask" in tools, tools
                assert ("ssh_workspace" in tools) == (index == 2)
                args = {"questions": [
                    {"question": "Target?", "choices": ["dev", "test"]},
                    {"question": "Formats?", "choices": ["pdf", "doc", "html"], "multi": True},
                    {"question": "Title?"},
                    {"question": "Comment?"}
                ]}
                delta = {"tool_calls": [{"index": 0, "id": "q", "type": "function",
                                         "function": {"name": "ask", "arguments": json.dumps(args)}}]}
                reason = "tool_calls"
            else:
                source = json.loads(data["messages"][-1]["content"])["rook_source"]
                assert source["kind"] == "user_interaction" and source["origin"] == "ask", source
                reply = source["content"]
                assert [a["chosen"] for a in reply["answers"]] == [["test"], ["pdf", "html"], ["План Б"], []], reply
                if index == 3:
                    seen.set()
                delta = {"content": "confirmed"}
                reason = "stop"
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
                run(home, model, "question_form_round_trip", seen, ssh=ssh)
        assert len(requests) == 4
