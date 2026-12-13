"""Git review on a disposable OpenSSH host. Git is installed in the container only."""
import http.server
from pathlib import Path
import tempfile
import threading
from rook_fixture import run
from rook_ssh import endpoint, output

if __name__ == "__main__":
    idle = threading.Event()
    idle.set()

    class NoModel(http.server.BaseHTTPRequestHandler):
        def do_POST(self):
            idle.clear()
            self.send_error(403)

    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), NoModel) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        Path("target").mkdir(exist_ok=True)
        with tempfile.TemporaryDirectory(dir="target") as folder:
            home = Path(folder).resolve()
            with endpoint(home) as ssh:
                output(ssh, "fixture.invalid", """
                    set -e
                    command -v git || apk add --no-cache git
                    cd /srv/test
                    git init -q
                    echo index > 'a[1].txt'
                    echo other > a1.txt
                    echo small > big
                    git add .
                    python3 -c 'print("x"*1100000)' > big
                    echo working > 'a[1].txt'
                    echo привет > 'новый файл'
                    ln -s /etc/passwd link
                """)
                run(home, server, "remote_git_round_trip", idle, ssh=ssh)
                assert output(ssh, "fixture.invalid", "cd /srv/test && git show ':a[1].txt'") == "index"
                assert output(ssh, "fixture.invalid", "cat '/srv/test/a[1].txt'") == "working"
