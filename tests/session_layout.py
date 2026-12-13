"""Two real GUI launches, with isolated PTYs and no shell integration."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import tomllib


def check(home):
    session = home / "rterm/session.toml"
    session.parent.mkdir()
    config = home / "test.toml"
    config.write_text("""
[terminal]
restore_session = true
[shell]
program = "/bin/sh"
args = ["-c", "pwd > opened; exec /bin/sleep 15"]
""")
    dirs = [home / s for s in ('one "title"', "two каталог", "three")]
    for directory in dirs:
        directory.mkdir()
    a, b, c = [{"Pane": {"Local": str(d)}} for d in dirs]
    layout = dict(nodes=[a, b, c, {"Vertical": 0.72}, {"Horizontal": 0.31}],
                  focus=2, zoomed=True)
    # The first tab's profile has been deleted. It must not move focus
    # onto the following tab or substitute a local shell for that profile.
    session.write_text('[[tab]]\ntmux_key = "missing"\n'
                       '[[tab]]\nactive = true\ntitle = "Editor"\nlayout_v1 = '
                       + json.dumps(json.dumps(layout)) +
                       '\n[[tab]]\ntitle = "Other"\ncwd = ' + json.dumps(str(home)) + '\n')
    env = dict(os.environ, HOME=str(home), XDG_CACHE_HOME=str(home),
               XDG_CONFIG_HOME=str(home), XDG_DATA_HOME=str(home))
    exe = Path("target/debug/rterm").resolve()
    for _ in range(2):
        subprocess.run([exe, "--config", config, "--render-test"], env=env,
                       cwd=home, timeout=30, check=True)
        tabs = tomllib.loads(session.read_text())["tab"]
        assert [t["title"] for t in tabs] == ["Editor", "Other"], tabs
        assert tabs[0]["active"] and tabs[0]["cwd"] == str(dirs[2]), tabs
        assert json.loads(tabs[0]["layout_v1"]) == layout, tabs
        for directory in dirs + [home]:
            marker = directory / "opened"
            assert marker.read_text().rstrip() == str(directory)
            marker.unlink()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as folder:
        check(Path(folder).resolve())
