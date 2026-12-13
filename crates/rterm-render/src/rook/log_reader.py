"""Fixed SSH reader. Only the hex path and integer limits cross the shell."""
import os
import stat
import sys
import time

path = bytes.fromhex(sys.argv[1])
last, seconds = map(int, sys.argv[2:])
cap = 4 * 1024**3
fd = os.open(path, os.O_RDONLY | os.O_NONBLOCK | os.O_NOFOLLOW)
info = os.fstat(fd)
if not stat.S_ISREG(info.st_mode):
    sys.exit(1)
end = info.st_size
out = sys.stdout.buffer
with os.fdopen(fd, "rb") as stream:
    if seconds:
        stream.seek(end)
        deadline = time.monotonic() + seconds
        pending = b""
        while time.monotonic() < deadline:
            chunk = stream.readline(65537)
            if not chunk:
                current = os.stat(path)
                if not os.path.samestat(info, current) or current.st_size < stream.tell():
                    sys.exit(1)
                time.sleep(0.1)
                continue
            pending += chunk
            if len(pending) > 65536 or stream.tell() - end > cap:
                sys.exit(1)
            if pending.endswith(b"\n"):
                out.write(pending)
                out.flush()
                pending = b""
    else:
        pos = end
        start = 0
        while last and pos:
            n = min(pos, 65536)
            pos -= n
            stream.seek(pos)
            block = stream.read(n)
            if len(block) != n or end - pos > cap + 65536:
                sys.exit(1)
            if pos + n == end:
                block = block.removesuffix(b"\n")
            count = block.count(b"\n")
            if count >= last:
                start = pos + len(block) - len(b"\n".join(block.rsplit(b"\n", last)[1:]))
                break
            last -= count
        if end - start > cap:
            sys.exit(1)
        stream.seek(start)
        while stream.tell() < end:
            data = stream.read(min(end - stream.tell(), 65536))
            if not data:
                sys.exit(1)
            out.write(data)
