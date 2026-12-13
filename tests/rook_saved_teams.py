"""Resume a named board in a new daemon with dependencies and a handoff."""
import http.server
import json
from pathlib import Path
import tempfile
import threading
from rook_fixture import run
from rook_ssh import endpoint

seen = threading.Event()


class Model(http.server.BaseHTTPRequestHandler):
    step = 0

    def do_POST(self):
        data = json.loads(self.rfile.read(int(self.headers['content-length'])))
        if data.get("stream"):
            index = Model.step
            Model.step += 1
            remote, stage = divmod(index, 13)
            tools = {t["function"]["name"] for t in data["tools"]}
            assert ("ssh_workspace" in tools) == bool(remote)
            assert ("team_tasks" in tools) == (stage != 12)
            latest = data["messages"][-1]
            if stage in (0, 6):
                assert ("START_BOARD" if stage == 0 else "CONTINUE_BOARD") in latest["content"], latest
                assert "@релиз" not in latest["content"]
            if stage == 7:
                result = json.loads(latest["content"])["rook_source"]["content"]
                board = json.loads(result)
                assert board["name"] == "релиз"
                first, second = board["tasks"]
                assert first["note"] == "Проверить сборку" and first["owner"] is None
                assert second["after"] == [1]
            actions = [
                {"action": "list"},
                {"action": "create", "title": "Сборка"},
                {"action": "create", "title": "Тесты", "after": [1]},
                {"action": "claim", "id": 1},
                {"action": "progress", "id": 1, "note": "Проверить сборку"},
                None,
                {"action": "list"},
                {"action": "claim", "id": 1},
                {"action": "complete", "id": 1},
                {"action": "claim", "id": 2},
                {"action": "complete", "id": 2},
                None, None,
            ]
            command = actions[stage]
            if command:
                delta = {"tool_calls": [{"index": 0, "id": f"tool{index}", "type": "function",
                                         "function": {"name": "team_tasks", "arguments": json.dumps(command)}}]}
            else:
                delta = {"content": {5: "paused", 11: "finished", 12: "plain"}[stage]}
                if stage == 12 and remote:
                    seen.set()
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
                run(home, model, "saved_team_restart", seen, ssh=ssh)
