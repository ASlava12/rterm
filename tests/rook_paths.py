"""Project file completion through real ACP and an isolated SSH endpoint."""
import http.server
from pathlib import Path
import tempfile
import threading
from rook_fixture import run
from rook_ssh import endpoint, output

def prepare(root):
    (root / "local").mkdir()
    (root / "local/проверка 1.txt").touch()
    (root / ".hidden").mkdir()
    (root / ".hidden/проверка.txt").touch()
    (root / "проверка-link").symlink_to(root / "local")
    (root / ".gitignore").write_text("проверка-ignored.txt\n")
    (root / "проверка-ignored.txt").touch()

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
                    cd /srv/test
                    mkdir remote .hidden
                    touch 'remote/проверка 1.txt' .hidden/проверка.txt
                    ln -s remote 'проверка-link'
                """)
                run(home, server, "project_path_hints_round_trip", idle, ssh=ssh, prepare=prepare)
