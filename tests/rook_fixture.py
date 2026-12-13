"""Local-only Rook test harness."""
import os
from pathlib import Path
import subprocess

def run(home, server, test, seen, ssh=None, extra_config="", prepare=None):
    rook = Path(os.environ.get("RTERM_ROOK", "../rook/target/debug/rook")).resolve()
    project = home / "project"
    project.mkdir()
    if prepare:
        prepare(project)
    env = dict(os.environ, RTERM_ROOK=str(rook), RTERM_TEST_ATTACHMENTS=str(project),
               RTERM_TEST_AGENTS=str(project), RTERM_TEST_REVIEW=str(project), RTERM_TEST_PROJECT=str(project),
               ROOK_HOME=str(home), ROOK_CONFIG_DIR=str(home), ROOK_LOG="error")
    if ssh:
        env["RTERM_TEST_ENDPOINT"] = str(ssh)
    (home / "config.toml").write_text(f"""
[agent]
model = "local"
install_servers = false
one_script = false
plan_first = false
[memory]
enabled = false
[web]
enabled = false
[execution_environment.profiles.lab]
kind = "ssh"
host = "fixture.invalid"
program = "{ssh or 'no-ssh-in-this-test'}"
remote_workspace = "/srv/test"
[models.local]
api = "openai"
model = "fixture"
url = "http://127.0.0.1:{server.server_port}/v1"
context_window = 128000
parallel = 3
{extra_config}
""")
    try:
        subprocess.run(["cargo", "test", "-p", "rterm-render", "--lib",
                        test, "--", "--ignored"], env=env, check=True)
        assert seen.is_set()
        return rook, env
    finally:
        subprocess.run([rook, "daemon", "stop"], env=env, timeout=15)
