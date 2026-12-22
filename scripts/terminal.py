#!/usr/bin/env python3
"""`pombo family` in a real terminal (a pseudo-terminal), which the pipes in
`family.sh` do not prove: the password does not show on screen, echo comes
back at the end, and a Ctrl+C halfway exits with 130, restores echo and saves
nothing.

    python3 -I scripts/terminal.py [BINARY]
    python3 -I scripts/terminal.py BINARY --family DATA   # only creates a family there

Linux/macOS only (`pty` does not exist on Windows). Exits with 1 if anything
fails.
"""
import os
import pty
import re
import select
import subprocess
import sys
import tempfile
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BINARY = sys.argv[1] if len(sys.argv) > 1 else os.path.join(ROOT, "target/release/pombo")
PATIENCE_S = 60
failures = 0


def check(ok, text):
    global failures
    print(f"  {'ok' if ok else 'FAILED'}: {text}")
    failures += 0 if ok else 1


class Terminal:
    """A process in a pseudo-terminal, with the echo state at the end.

    After the program the shell prints its rc and the terminal state (`echo`
    or `-echo`). A Ctrl+C that arrives before the program turns echo off is a
    SIGINT to the whole group: the shell traps it (a handler, unlike ignoring
    it, is not inherited), so it lives on to print the program's rc."""

    def __init__(self, command):
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            os.execv("/bin/sh", ["sh", "-c", f'trap true INT; {command}; echo "rc=$?"; stty -a'])
        self.output = b""

    def expect(self, pattern):
        """Reads until `pattern` shows up, under one generous patience, so a
        changed prompt fails with what came instead of hanging."""
        end = time.monotonic() + PATIENCE_S
        while not re.search(pattern, self.output):
            if not select.select([self.fd], [], [], max(0.0, end - time.monotonic()))[0]:
                raise AssertionError(f"{pattern!r} not in {PATIENCE_S} s; got: {self.output[-300:]!r}")
            try:
                chunk = os.read(self.fd, 4096)
            except OSError:
                chunk = b""
            if not chunk:
                raise AssertionError(f"{pattern!r} never showed up; got: {self.output[-300:]!r}")
            self.output += chunk
        return re.search(pattern, self.output)

    def write(self, text):
        os.write(self.fd, text)

    def finish(self):
        m = self.expect(rb"rc=(\d+)")
        self.expect(rb"(^|\s)-?echo(\s|$)")
        after = self.output[m.end():]
        echo = re.search(rb"(^|\s)(-?echo)(\s|$)", after).group(2)
        os.waitpid(self.pid, 0)
        return int(m.group(1)), echo == b"echo"


def confirm_groups(t):
    """Answers the two groups `criar` asks for, with the code it showed."""
    t.expect(rb"gives up\): $")
    groups = re.findall(rb"\b\d+ ([0-9A-Z]{5})\b", t.output)[:14]
    for turn in range(2):
        n = int(re.findall(rb"group (\d+) \(empty", t.output)[-1])
        t.output = b""
        t.write(groups[n - 1] + b"\n")
        if turn == 0:
            t.expect(rb"gives up\): $")


def main():
    d = tempfile.mkdtemp(prefix="pombo-terminal.", dir="/var/tmp")
    pombo = lambda data: f"{BINARY} --data {d}/{data}"

    print("== create with a file: the password does not show and echo comes back")
    t = Terminal(f"{pombo('a')} family create --file {d}/root.pombo")
    confirm_groups(t)
    suggested = t.expect(rb"the file\):\r?\n +([a-z-]+)\r?\n").group(1)
    t.expect(rb"suggested one\): $")
    t.output = b""
    t.write(b"\n")
    t.expect(rb"again: $")
    t.write(suggested + b"\n")
    rc, echo = t.finish()
    check(rc == 0 and b"Family created" in t.output, f"family created (rc={rc})")
    check(suggested not in t.output, "the typed password does not show on screen")
    check(echo, "echo came back at the end")

    print("== Ctrl+C halfway through the password")
    t = Terminal(f"{pombo('b')} family create --file {d}/b.pombo")
    confirm_groups(t)
    t.expect(rb"suggested one\): $")
    t.write(b"\x03")
    rc, echo = t.finish()
    check(rc == 130, f"exits with 130 (rc={rc})")
    check(echo, "echo came back")
    nothing = not any(os.path.exists(os.path.join(d, f)) for f in ("b/family.json", "b/admin-key", "b.pombo"))
    check(nothing, "nothing was saved")

    subprocess.run(["rm", "-rf", d], check=False)
    print("\nALL GOOD" if failures == 0 else f"\n{failures} checks failed")
    sys.exit(1 if failures else 0)


def create_family(data):
    """A family without a root file, for the other runs."""
    t = Terminal(f"{BINARY} --data {data} family create")
    confirm_groups(t)
    rc, _ = t.finish()
    sys.exit(rc)


if __name__ == "__main__":
    if sys.argv[2:3] == ["--family"]:
        create_family(sys.argv[3])
    main()
