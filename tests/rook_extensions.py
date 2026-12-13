"""Real Rook configuration and daemon with an isolated stdio MCP peer."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def serve(log):
    with open(log, "a") as out:
        print("started", file=out)
    for line in sys.stdin:
        data = json.loads(line)
        if "id" not in data:
            continue
        result = {}
        if data.get("method") == "initialize":
            result = {"protocolVersion": data["params"]["protocolVersion"],
                      "capabilities": {"tools": {}},
                      "serverInfo": {"name": "fixture", "version": "1"}}
        elif data.get("method") == "tools/list":
            result = {"tools": [{"name": "sample", "description": "Fixture",
                                 "inputSchema": {"type": "object", "properties": {}}}]}
        print(json.dumps({"jsonrpc": "2.0", "id": data["id"], "result": result}), flush=True)


def check(home):
    rook = Path(os.environ.get("RTERM_ROOK", "../rook/target/debug/rook")).resolve()
    project = home / "repo"
    skill = project / ".rook/skills/fixture-skill"
    skill.mkdir(parents=True)
    (skill / "SKILL.md").write_text("---\nname: fixture-skill\ndescription: fixture\nversion: 1.0.0\n---\nfixture body\n")
    env = dict(os.environ, RTERM_ROOK=str(rook), RTERM_TEST_PROJECT=str(project),
               ROOK_HOME=str(home), ROOK_CONFIG_DIR=str(home), ROOK_LOG="error")
    record = home / "launches"
    config = home / "config.toml"
    config.write_text(f"""# original comment
[agent]
install_servers = false
[[mcp]]
name = "fixture"
command = {json.dumps(sys.executable)}
args = {json.dumps([str(Path(__file__).resolve()), "--server", str(record)])}
env = {{ SAMPLE = "private-value" }}
[[hooks]]
event = "post_tool"
command = "echo private-hook"
""")
    try:
        subprocess.run([rook, "daemon", "start"], cwd=project, env=env, check=True, timeout=30)
        subprocess.run(["cargo", "test", "-p", "rterm-render", "--lib",
                        "extensions_round_trip", "--", "--ignored"], env=env, check=True)
        text = config.read_text()
        assert "original comment" in text and "private-hook" in text and "private-value" in text
        assert len(record.read_text().splitlines()) >= 2
    finally:
        subprocess.run([rook, "daemon", "stop"], cwd=project, env=env, timeout=15)


if __name__ == "__main__":
    if sys.argv[1:2] == ["--server"]:
        serve(sys.argv[2])
    else:
        Path("target").mkdir(exist_ok=True)
        with tempfile.TemporaryDirectory(dir="target") as folder:
            check(Path(folder).resolve())
