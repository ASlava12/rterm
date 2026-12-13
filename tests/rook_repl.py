"""Live SSH PTY round trip through the local fixture and Rook's input actions."""
import os
from pathlib import Path
import subprocess
import tempfile

from rook_ssh import endpoint


if __name__ == "__main__":
    root = Path(__file__).resolve().parents[1]
    (root / "target").mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=root / "target") as tmp, endpoint(Path(tmp)) as ssh:
        run = subprocess.run(
            ["cargo", "test", "-p", "rterm-render", "ssh_python_interpreter",
             "--", "--ignored", "--nocapture"],
            cwd=root, env={**os.environ, "RTERM_REPL_FIXTURE": str(ssh)},
            check=True, timeout=180, text=True, stdout=subprocess.PIPE,
        )
        print(run.stdout)
        if "1 passed" not in run.stdout:
            raise RuntimeError("SSH interpreter test did not run")


def capture(folder, app, command, lines):
    import pty
    import select
    import time

    master, slave = pty.openpty()
    with subprocess.Popen(
        command, stdin=slave, stdout=slave, stderr=slave, cwd=folder,
        env={**os.environ, "HOME": str(folder), "TERM": "xterm-256color"},
    ) as proc:
        os.close(slave)
        try:
            for i, line in enumerate(lines):
                if i:
                    os.write(master, line + b"\r")
                data = b""
                deadline = time.monotonic() + 8
                while select.select([master], [], [], .25 if data else 5)[0]:
                    chunk = os.read(master, 4096)
                    if not chunk or time.monotonic() > deadline:
                        raise RuntimeError(f"No stable prompt from {app}")
                    data += chunk
                if not data:
                    raise RuntimeError(f"Empty trace from {app}")
                (folder / f"{app}-{i}").write_bytes(data)
        finally:
            os.close(master)
            if proc.poll() is None:
                proc.kill()


if __name__ == "__main__" and os.name == "posix":
    import shutil
    sqlite = "/usr/bin/sqlite3" if Path("/usr/bin/sqlite3").exists() else shutil.which("sqlite3")
    if sqlite and shutil.which("node"):
        with tempfile.TemporaryDirectory(dir=root / "target") as tmp:
            capture(Path(tmp), "SQLite", [sqlite, "-init", os.devnull, ":memory:"],
                    [b"", b"SELECT (", b"6*7", b");", b"bad;"])
            capture(Path(tmp), "Node.js", ["node", "-i"], [b"", b"6*7"])
            run = subprocess.run(
                ["cargo", "test", "-p", "rterm-render", "replay_local_interpreters",
                 "--", "--ignored", "--nocapture"],
                cwd=root, env={**os.environ, "RTERM_REPL_TRACES": tmp}, check=True,
                text=True, stdout=subprocess.PIPE,
            )
            print(run.stdout)
            if "1 passed" not in run.stdout:
                raise RuntimeError("Local interpreter test did not run")
    else:
        print("Skipping local traces. Install node and sqlite3 to run both.")
