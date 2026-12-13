"""Ephemeral OpenSSH endpoint. Uses the locally built Rook test image only."""
from contextlib import contextmanager
import shlex
import subprocess
import time


def output(*args):
    return subprocess.check_output(args, text=True).strip()


@contextmanager
def endpoint(home):
    keys = home / "fixture"
    keys.mkdir()
    for name in ("host", "client"):
        output("ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", keys / name)
    (keys / "authorized_keys").write_bytes((keys / "client.pub").read_bytes())
    (keys / "sshd_config").write_text("""Port 22
ListenAddress 0.0.0.0
HostKey /fixture/host
AuthorizedKeysFile /fixture/authorized_keys
PermitRootLogin prohibit-password
PasswordAuthentication no
KbdInteractiveAuthentication no
UsePAM no
StrictModes no
LogLevel ERROR
Subsystem sftp internal-sftp
""")
    container = output("docker", "run", "--pull", "never", "--detach",
                       "--publish", "127.0.0.1::22", "--mount",
                       f"type=bind,source={keys},target=/fixture,readonly",
                       "rook-ssh-fixture:20261014")
    try:
        port = output("docker", "port", container, "22/tcp").rsplit(":", 1)[1]
        hostkey = (keys / "host.pub").read_text()
        (keys / "known_hosts").write_text(f"[127.0.0.1]:{port} {hostkey}")
        config = home / "ssh_config"
        config.write_text(f"""Host fixture.invalid
 HostName 127.0.0.1
 Port {port}
 User root
 IdentityFile "{keys}/client"
 UserKnownHostsFile "{keys}/known_hosts"
 IdentitiesOnly yes
 BatchMode yes
 StrictHostKeyChecking yes
""")
        wrapper = home / "ssh"
        wrapper.write_text(f'#!/bin/sh\nexec /usr/bin/ssh -F {shlex.quote(str(config))} "$@"\n')
        wrapper.chmod(0o700)
        for _ in range(40):
            if subprocess.run([wrapper, "fixture.invalid", "mkdir -p /srv/test"],
                              stderr=subprocess.DEVNULL, timeout=5).returncode == 0:
                break
            time.sleep(.25)
        else:
            raise RuntimeError("SSH test endpoint unavailable")
        yield wrapper
    finally:
        output("docker", "rm", "-f", container)
