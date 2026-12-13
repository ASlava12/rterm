"""Both agents hold distinct claims before either can finish."""
import http.server
import json
from pathlib import Path
import tempfile
import threading
from rook_fixture import run
from rook_ssh import endpoint
import time

seen = threading.Event()


class Model(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        data = json.loads(self.rfile.read(int(self.headers['content-length'])))
        if data.get("stream"):
            users = [m["content"] for m in data["messages"] if m["role"] == "user"]
            key = next(k for k in ("DIRECT_NEW", "DIRECT_QA", "DIRECT_BUILD", "FOLLOW_QA", "TEAM_REOPEN", "WORK_A", "WORK_B", "TEAM_DAEMON", "CHILD_BETA", "CHILD_ALPHA", "ROOT_TASK") if k in str(users))
            calls = [m for m in data["messages"] if m["role"] == "tool"]
            tools = {t["function"]["name"] for t in data["tools"]}
            assert "team_tasks" in tools, tools
            remote = int("ssh_workspace" in tools)
            stage = len(calls)
            command = None
            if key == "DIRECT_NEW":
                assert "team_role_history" in str(data["messages"])
                assert "snapshot-731" not in str(data["messages"])
                assert all(k not in str(users) for k in ("@new",":reader"))
            elif key in ("DIRECT_QA", "DIRECT_BUILD"):
                messages = str(data["messages"])
                assert "team_role_history" in messages and "TEAM_REOPEN" not in messages
                assert ("snapshot-731" in messages) == (key == "DIRECT_QA")
                assert ("FOLLOW_QA_DONE" in messages) == (key == "DIRECT_QA")
                assert ("WORK_B_DONE" in messages) == (key == "DIRECT_BUILD")
                assert not calls and ":qa" not in str(users) and ":build" not in str(users)
            elif key == "TEAM_DAEMON":
                assert "/background" not in str(users) and "@сборка" not in str(users)
                if stage < 2:
                    command = ("team_tasks", {"action":"create", "title":["Тесты","Сборка"][stage]})
                elif stage == 2:
                    schema = next(t["function"] for t in data["tools"] if t["function"]["name"] == "delegate")
                    assert "role" in schema["parameters"]["properties"]["tasks"]["items"]["oneOf"][1]["properties"]
                    command = ("delegate", {"tasks":[{"role":"qa","task":"WORK_A"},{"role":"build","task":"WORK_B"}],"context":"none"})
                elif stage == 3:
                    command = ("team_tasks", {"action":"list"})
                else:
                    board = json.loads(json.loads(calls[-1]["content"])["rook_source"]["content"])
                    assert len(board["notes"]) == 2 and all(t["done"] for t in board["tasks"]), board
            elif key == "TEAM_REOPEN":
                if "TEAM_REOPEN" in str(data["messages"][-1]["content"]):
                    command = ("team_tasks", {"action":"list"})
                elif "FOLLOW_QA_DONE" not in str(calls[-1]):
                    board = json.loads(json.loads(calls[-1]["content"])["rook_source"]["content"])
                    assert set(board["roster"]) == {"qa","build"}
                    command = ("delegate", {"tasks":[{"role":"qa","task":"FOLLOW_QA"}],"context":"none"})
                    assert board["name"] == "сборка" and {n["text"] for n in board["notes"]} == {"WORK_A", "WORK_B"}
            elif key == "FOLLOW_QA":
                messages = str(data["messages"])
                assert "team_role_history" in messages and "WORK_A_DONE" in messages, messages[-800:]
                assert "WORK_B_DONE" not in messages
            elif key in ("WORK_A","WORK_B"):
                task = 1 if key == "WORK_A" else 2
                if stage == 0:
                    command = ("team_tasks", {"action":"claim","id":task})
                elif stage == 1:
                    command = ("team_tasks", {"action":"remember","note":key})
                elif stage == 2:
                    until = time.monotonic() + 20
                    while not (home / "project" / f"live-team-{remote}").exists():
                        assert time.monotonic() < until, calls
                        time.sleep(.04)
                    command = ("team_tasks", {"action":"list"})
                elif stage == 3:
                    board = json.loads(json.loads(calls[-1]["content"])["rook_source"]["content"])
                    assert {n["text"] for n in board["notes"]} == {"WORK_A", "WORK_B"}
                    command = ("team_tasks", {"action":"complete","id":task})
            elif key == "ROOT_TASK":
                assert "/team ROOT_TASK" not in str(users)
                if stage < 2:
                    command = ("team_tasks", {"action":"create", "title":["Проверка","Сборка"][stage]})
                elif stage == 2:
                    assert "delegate" in tools, tools
                    command = ("delegate", {"tasks":["CHILD_ALPHA","CHILD_BETA"],"context":"none"})
                elif stage == 3:
                    result = json.loads(calls[-1]["content"])["rook_source"]["content"]
                    assert result.startswith("rook-team-v1 "), result[:100]
                    if remote:
                        command = ("team_tasks", {"action":"list"})
                    else:
                        # End without list. Replay must recover the delegate snapshot.
                        assert json.loads(result.splitlines()[0].split(" ", 1)[1])["revision"] == 6
                else:
                    result = json.loads(calls[-1]["content"])["rook_source"]["content"]
                    board = json.loads(result)
                    if remote and stage == 4:
                        assert board["tasks"][1]["owner"] is None, board
                        command = ("team_tasks", {"action": "claim", "id": 2})
                    elif remote and stage == 5:
                        assert board["actor"] == board["tasks"][1]["owner"], board
                        command = ("team_tasks", {"action": "complete", "id": 2})
                    else:
                        assert board["revision"] == (8 if remote else 6), board
                        assert all(t["done"] for t in board["tasks"]), board
                        if remote:
                            seen.set()
            else:
                task = 1 if key == "CHILD_ALPHA" else 2
                if stage == 0:
                    command = ("team_tasks", {"action":"claim","id":task})
                elif stage == 1:
                    until = time.monotonic() + 10
                    while not (home / "project" / f"observed-{remote}").exists():
                        assert time.monotonic() < until, calls
                        time.sleep(.02)
                    # The SSH worker returns without completing. The lead must reclaim it.
                    if not remote or task == 1:
                        command = ("team_tasks", {"action": "complete", "id": task})
            if command:
                name, args = command
                delta = {"tool_calls": [{"index": 0, "id": key + str(len(calls)), "type": "function",
                                         "function": {"name": name, "arguments": json.dumps(args)}}]}
            else:
                delta = {"content": key + "_DONE"}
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
                run(home, model, "team_board_round_trip", seen, ssh=ssh)
