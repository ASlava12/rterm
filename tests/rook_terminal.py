"""Run an interactive shell command over an isolated SSH PTY and replay its markers."""
import os
from pathlib import Path
import re
import select
import subprocess
import time
import tempfile

from rook_ssh import endpoint


def prompt_trace(root, home, ssh):
    hook = (root / "crates/rterm-render/src/rook/enable.sh").read_bytes().strip()
    commands = [hook, b"(exit 37)", b"true", b"missing_rterm_command"]
    with subprocess.Popen(
        [ssh, "-tt", "fixture.invalid", "exec /bin/sh -i"],
        env={**os.environ, "TERM": "xterm-256color"},
        stdin=subprocess.PIPE, stdout=subprocess.PIPE,
    ) as proc:
        try:
            for index, cmd in enumerate(commands):
                proc.stdin.write(cmd + b"\n")
                proc.stdin.flush()
                data = b""
                deadline = time.monotonic() + 10
                while not re.search(rb"\[rt:\d+:\d+\] *(?:\x1b\[6n)?$", data):
                    if not select.select([proc.stdout], [], [], max(0, deadline - time.monotonic()))[0]:
                        raise RuntimeError(f"No tagged prompt after {cmd!r}: {data!r}")
                    chunk = os.read(proc.stdout.fileno(), 4096)
                    if not chunk:
                        raise RuntimeError("Unexpected SSH EOF")
                    data += chunk
                (home / f"{index}.pty").write_bytes(data)
            proc.communicate(b"exit 0\n", timeout=5)
            if proc.returncode:
                raise RuntimeError("SSH command failed")
        finally:
            if proc.poll() is None:
                proc.kill()
    replay = subprocess.run(
        ["cargo", "test", "-p", "rterm-render", "ssh_terminal_prompt_status",
         "--", "--ignored", "--nocapture"],
        cwd=root, env={**os.environ, "RTERM_SH_TRACE": str(home)}, check=True,
        text=True, stdout=subprocess.PIPE,
    )
    print(replay.stdout)
    if "1 passed" not in replay.stdout:
        raise RuntimeError("SSH prompt test did not run")


def main():
    root = Path(__file__).resolve().parents[1]
    # The Alpine fixture has ash. Emit the same boundaries as the Bash hook.
    command = (rb"printf '\033]133;C\007error: missing dependency\n'; "
               rb"for n in 1 2 3 4 5 6 7 8; do echo building; done; "
               rb"echo 'progress #'; sleep 63; (exit 37); "
               rb"""printf '\033]133;D;%d\007' "$?"; exit 0""" + b"\n")
    scratch = root / "target"
    scratch.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=scratch) as tmp:
        home = Path(tmp)
        with endpoint(home) as ssh:
            prompt_trace(root, home, ssh)
            result = subprocess.run(
                [ssh, "-tt", "fixture.invalid", "exec /bin/sh -i"],
                cwd=root, env={**os.environ, "TERM": "xterm-256color"},
                input=command,
                stdout=subprocess.PIPE, timeout=90, check=True,
            ).stdout
        start = result.index(b"\x1b]133;C\x07")
        end = result.index(b"\x1b]133;D;37\x07", start)
        trace = home / "build.pty"
        trace.write_bytes(result[start:end + len(b"\x1b]133;D;37\x07")])
        replay = subprocess.run(
            ["cargo", "test", "-p", "rterm-render", "ssh_terminal_long_command",
             "--", "--ignored", "--nocapture"],
            cwd=root, env={**os.environ, "RTERM_SSH_TRACE": str(trace)}, check=True,
            text=True, stdout=subprocess.PIPE,
        )
        print(replay.stdout)
        if "1 passed" not in replay.stdout:
            raise RuntimeError("SSH trace test did not run")


if __name__ == "__main__":
    main()
