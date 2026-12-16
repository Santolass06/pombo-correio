#!/usr/bin/env python3
"""What a person feels, in numbers, measured with the real binary on this
machine: how long the receiver takes to be ready, a small file sent by name
(discovery included) and by address, the throughput of a large file, and the
resend of a file that already arrived. The name is timed after the mDNS quiet
window: a search started right after another answer waits for the responder's
rate limit (RFC 6762 §6), not for Pombo. With --app, also how long the window
takes to show its tabs.

    python3 -I scripts/metrics.py [--mib 400] [--app]

Each run goes to /var/tmp/pombo-metrics.jsonl, on this machine only (the
numbers say which machine it is, so they do not go into the repository), and
is compared with the previous one: WORSE marks what got more than 25% worse.
A number only means something next to another from the same machine.

The large file and the resend include the receiver syncing the file to disk
before it shows it, so they follow the disk: where they swing between two
levels with the same binary, time a synced write of the same size alone
(`dd if=/dev/urandom of=/var/tmp/x bs=1M count=300 conv=fsync`) before
blaming the app. The laptop's disk alone gave 580 or 31 MB/s.
"""
import argparse
import hashlib
import json
import os
import platform
import shutil
import re
import threading
import subprocess
import sys
import tempfile
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BINARY = os.path.join(ROOT, "target/release/pombo")
HISTORY = "/var/tmp/pombo-metrics.jsonl"
HIGHER_IS_BETTER = {"large_file_mb_per_s"}
MDNS_QUIET_WINDOW_S = 1.2


def pombo(data, *args, **kw):
    return subprocess.run([BINARY, "--data", data, *args], capture_output=True, text=True, **kw)


def identity(data):
    lines = pombo(data, "identity").stdout.splitlines()
    return lines[0], lines[1].split(": ", 1)[1]


def port_announced(process):
    """The receiver binds port 0 and says which port it got; the rest of its
    output is drained so a full pipe never stalls it."""
    for line in process.stdout:
        found = re.search(r"\bport (\d+)\s*$", line)
        if found:
            threading.Thread(target=lambda: [None for _ in process.stdout], daemon=True).start()
            return int(found.group(1))
    raise SystemExit("the receiver exited before saying its port")


def timed(run):
    t0 = time.monotonic()
    r = run()
    return time.monotonic() - t0, r


def sha(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


def measure(mib, app):
    work = tempfile.mkdtemp(prefix="pombo-metrics.", dir="/var/tmp")
    sender, receiver = os.path.join(work, "s"), os.path.join(work, "r")
    small, large = os.path.join(work, "small.bin"), os.path.join(work, "large.bin")
    with open(small, "wb") as f:
        f.write(os.urandom(1 << 20))
    with open(large, "wb") as f:
        for _ in range(mib):
            f.write(os.urandom(1 << 20))
    _, sender_number = identity(sender)
    name, receiver_number = identity(receiver)
    out = {}
    process = None
    try:
        t0 = time.monotonic()
        process = subprocess.Popen(
            [BINARY, "--data", receiver, "receive", "--port", "0", "--accept", sender_number],
            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
        port = port_announced(process)
        out["receiver_ready_s"] = time.monotonic() - t0

        def send(path, destination, confirm=True):
            extra = ["--confirm", receiver_number] if confirm else []
            r = pombo(sender, "send", path, destination, *extra, timeout=600)
            if r.returncode != 0:
                raise SystemExit(f"send to {destination} failed: {r.stdout}{r.stderr}")

        out["small_file_by_address_s"], _ = timed(lambda: send(small, f"127.0.0.1:{port}"))
        os.remove(os.path.join(receiver, "received", "small.bin"))
        time.sleep(MDNS_QUIET_WINDOW_S)
        out["small_file_by_name_s"], _ = timed(lambda: send(small, name, confirm=False))
        seconds, _ = timed(lambda: send(large, f"127.0.0.1:{port}", confirm=False))
        out["large_file_mb_per_s"] = mib * 1048576 / 1e6 / seconds
        out["large_file_mib"] = mib
        if sha(large) != sha(os.path.join(receiver, "received", "large.bin")):
            raise SystemExit("the large file arrived different")
        out["resend_of_a_file_already_there_s"], _ = timed(lambda: send(large, f"127.0.0.1:{port}", confirm=False))
    finally:
        if process:
            process.terminate()
            process.wait(timeout=10)
        shutil.rmtree(work, ignore_errors=True)

    if app:
        sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
        import drive
        drive.build()
        t0 = time.monotonic()
        with drive.App():
            out["app_tabs_on_screen_s"] = time.monotonic() - t0
    return out


def report(now, before):
    for key, value in now.items():
        line = f"  {key:28} {value:10.2f}"
        if before and key in before:
            old = before[key]
            change = (value - old) / old if old else 0
            worse = -change if key in HIGHER_IS_BETTER else change
            line += f"   before {old:10.2f}  {change:+.0%}{'  WORSE' if worse > 0.25 else ''}"
        print(line)


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--mib", type=int, default=400)
    p.add_argument("--app", action="store_true")
    args = p.parse_args()
    if not os.access(BINARY, os.X_OK):
        raise SystemExit(f"{BINARY} missing: cargo build --release -p pombo-correio")
    previous = None
    if os.path.exists(HISTORY):
        with open(HISTORY) as f:
            runs = [json.loads(line) for line in f if line.strip()]
        same = [r for r in runs if r.get("mib") == args.mib and r.get("host") == platform.node() and r.get("machine") == platform.machine()]
        previous = same[-1]["metrics"] if same else None
    now = measure(args.mib, args.app)
    commit = subprocess.run(["git", "-C", ROOT, "rev-parse", "--short", "HEAD"], capture_output=True, text=True).stdout.strip()
    with open(HISTORY, "a") as f:
        f.write(json.dumps({"at": int(time.time()), "commit": commit, "host": platform.node(), "machine": platform.machine(), "mib": args.mib, "metrics": now}) + "\n")
    print(f"metrics at {commit} ({args.mib} MiB):")
    report(now, previous)


if __name__ == "__main__":
    main()
