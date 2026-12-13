"""Reattach a real remote editor in an isolated ephemeral OpenSSH container."""
import os
from pathlib import Path
import subprocess
import tempfile

from rook_ssh import endpoint, output

if __name__ == "__main__":
    Path("target").mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir="target") as folder:
        home = Path(folder).resolve()
        with endpoint(home) as ssh:
            output(ssh, "fixture.invalid", "apk add --no-cache tmux vim bash zsh")
            env = dict(os.environ, PATH=str(home) + os.pathsep + os.environ["PATH"],
                       RTERM_MUX_TEST=str(ssh))
            subprocess.run(["cargo", "test", "-p", "rterm-app", "--bin", "rterm",
                            "ssh_tmux_restore_editor", "--", "--ignored", "--nocapture"],
                           env=env, check=True, timeout=180)
            assert output(ssh, "fixture.invalid", "cat /srv/test/notes") == "before-after"
            subprocess.run(["cargo", "test", "-p", "rterm-render",
                            "ssh_tmux_background_result", "--", "--ignored", "--nocapture"],
                           env=env, check=True, timeout=180)
