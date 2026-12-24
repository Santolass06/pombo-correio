#!/usr/bin/env python3
"""Updates the real app on this machine (Linux), from a list served here.

    python3 -I scripts/updates.py

Builds the app twice (this version and the next one), with a signing key made
for this run and thrown away, and looks at what a person sees: the card, "Later",
an update signed by somebody else, an old version offered under a new number,
and the update that is ours, which must keep the identity. The binaries are
marked as an AppImage the way Tauri's bundler does it; no AppImage is made.
"""
import functools
import http.server
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import threading

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import drive
from drive import App, ROOT, check, wait_for

UI = os.path.join(ROOT, "ui")
NOT_OURS = "this update is not ours: nothing was installed"
MARK = b"__TAURI_BUNDLE_TYPE_VAR_"


def tauri(*args):
    r = subprocess.run(["npx", "tauri", *args], cwd=UI, capture_output=True, text=True, env=dict(os.environ, CI="true"))
    if r.returncode != 0:
        raise SystemExit(f"tauri {args[0]} failed:\n{r.stderr[-2000:]}")


def key(folder, name):
    path = os.path.join(folder, name)
    tauri("signer", "generate", "--ci", "-p", "", "-w", path)
    return path


def sign(path, private, version):
    tauri("signer", "sign", "-f", private, "-p", "", *(["--app-version", version] if version else []), path)
    with open(path + ".sig", encoding="utf-8") as f:
        return f.read()


def build(version, config, to):
    tauri("build", "--debug", "--no-bundle", "--config", json.dumps({"version": version, "plugins": {"updater": config}}))
    shutil.copy(drive.BINARY, to)


def as_appimage(source, to):
    with open(source, "rb") as f:
        whole = f.read()
    if whole.count(MARK + b"UNK") != 1:
        raise SystemExit("the mark of the bundle is not where Tauri's bundler looks for it")
    with open(to, "wb") as f:
        f.write(whole.replace(MARK + b"UNK", MARK + b"APP"))
    os.chmod(to, 0o755)


def same(a, b):
    with open(a, "rb") as x, open(b, "rb") as y:
        return x.read() == y.read()


class Releases(http.server.SimpleHTTPRequestHandler):
    asked = 0

    def do_GET(self):
        if self.path == "/latest.json":
            Releases.asked += 1
        super().do_GET()

    def log_message(self, *_):
        pass


def runs(path):
    """Whether some process runs the file that is now at `path`."""
    for pid in filter(str.isdigit, os.listdir("/proc")):
        try:
            if os.readlink(f"/proc/{pid}/exe") == path:
                return True
        except OSError:
            pass
    return False


def main():
    here = tempfile.mkdtemp(prefix="pombo-updates.", dir="/var/tmp")
    served = os.path.join(here, "served")
    os.makedirs(served)
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(Releases, directory=served))
    threading.Thread(target=server.serve_forever, daemon=True).start()
    at = f"http://127.0.0.1:{server.server_port}"
    try:
        ours, theirs = key(here, "ours"), key(here, "theirs")
        with open(ours + ".pub", encoding="utf-8") as f:
            config = {"pubkey": f.read(), "endpoints": [f"{at}/latest.json"], "dangerousInsecureTransportProtocol": True}
        plain, new = os.path.join(here, "plain"), os.path.join(served, "new")
        build("0.1.0", config, plain)
        build("0.1.1", config, new)
        old = os.path.join(served, "old")
        as_appimage(plain, old)
        as_appimage(new, new)
        installed = os.path.join(here, "Pombo-Correio.AppImage")
        shutil.copy(old, installed)
        drive._built = True
        drive.looks_for_updates = True
        data = tempfile.mkdtemp(prefix="pombo-app.", dir="/var/tmp")

        def offer(version, file, signature):
            with open(os.path.join(served, "latest.json"), "w") as f:
                json.dump({"version": version, "notes": "What changed: <b>nothing</b>",
                           "platforms": {t: {"url": f"{at}/{file}", "signature": signature} for t in ("linux-x86_64", "linux-aarch64")}}, f)
            for folder, _, files in os.walk(data):
                if "last-look" in files:
                    os.remove(os.path.join(folder, "last-look"))

        def number(app):
            app.press("Settings")
            return wait_for(lambda: re.search(r"\d{5}(?: \d{5}){5}", app.text()), 10, "the app's number").group(0)

        print("== a newer version, on an app the system installed")
        offer("0.1.1", "new", sign(new, ours, "0.1.1"))
        drive.BINARY = plain
        with App(data) as app:
            app.wait_text("Pombo-Correio 0.1.1 is out")
            check("What changed: <b>nothing</b>" in app.text(), "the card says what changed, as plain text")
            check("update it the same way" in app.text() and "Install\n" not in app.text(), "it says to update it the same way, and offers no button")
            app.audit("the card of an update")
            identity = number(app)
            app.press("Later")
            wait_for(lambda: "is out" not in app.text(), 10, "card gone")
            check(True, "«Later» takes the card away")
        asked = Releases.asked
        with App(data) as app:
            number(app)
            check(Releases.asked == asked and "is out" not in app.text(), "opened again the same day, it does not ask again")

        drive.BINARY = installed
        for what, version, file, private, signed in [
            ("signed by somebody else", "0.1.1", "new", theirs, "0.1.1"),
            ("an old version under a new number", "9.0.0", "old", ours, "0.1.0"),
            ("ours, but it does not say its version", "9.0.0", "old", ours, None),
        ]:
            print(f"== {what}")
            offer(version, file, sign(os.path.join(served, file), private, signed))
            with App(data) as app:
                app.wait_text(f"Pombo-Correio {version} is out")
                app.press("Install", exact=True)
                app.wait_text(NOT_OURS, 60)
                check(same(installed, old) and "is out" not in app.text(), "nothing was installed, and the old app goes on")
                check(not os.path.exists(installed + ".previous"), "and nothing is left beside it")

        print("== an update that is ours")
        offer("0.1.1", "new", sign(new, ours, "0.1.1"))
        with App(data) as app:
            app.wait_text("Pombo-Correio 0.1.1 is out")
            app.press("Install", exact=True)
            wait_for(lambda: same(installed, new), 60, "new version in place")
            wait_for(lambda: runs(installed), 60, "new version running")
            check(True, "the new version is in place and opened by itself")
            wait_for(lambda: not os.path.exists(installed + ".previous"), 60, "the old version gone after the new one started")
            check(True, "the one it replaced goes away only then")
        offer("0.1.1", "new", sign(new, ours, "0.1.1"))
        asked = Releases.asked
        with App(data) as app:
            check(number(app) == identity, "the identity is the same")
            wait_for(lambda: Releases.asked > asked, 20, "question to the list")
            check("is out" not in app.text(), "and there is nothing newer")

        print("== installing without asking")
        shutil.copy(old, installed + ".old")
        os.replace(installed + ".old", installed)
        offer("0.1.1", "new", sign(new, ours, "0.1.1"))
        with App(data) as app:
            app.wait_text("Pombo-Correio 0.1.1 is out")
            check(same(installed, old), "off until somebody turns it on")
            app.press("Settings")
            app.switch("Install updates without asking")
            wait_for(lambda: same(installed, new) and runs(installed), 60, "new version running")
            check(True, "turned on, it installs by itself")
    finally:
        server.shutdown()
        shutil.rmtree(here, ignore_errors=True)


if __name__ == "__main__":
    drive.finish([main])
