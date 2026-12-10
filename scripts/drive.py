#!/usr/bin/env python3
"""Drives the app (Linux desktop) through WebDriver: presses buttons by their
text, types into fields, reads what is on screen. Proves the interface loaded
and does what it says, not just that the process started.

    python3 -I scripts/drive.py            # the Family tab run

Uses `tauri-driver` (cargo install tauri-driver) and the system's
`WebKitWebDriver`; speaks the WebDriver protocol over HTTP, with no other
dependencies. First builds the app in debug **with the interface embedded**
(`tauri build --debug`): the `tauri dev` one loaded the interface of whoever
was on the Vite port, which could be another tree.
Each session has its own data folder (XDG_DATA_HOME) in /var/tmp: the app's
real data is never touched.

As a module, for other runs:

    with App() as app:
        app.press("Family")
        app.wait_text("No family yet")
"""
import http.client
import json
import os
import re
import select
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import urllib.request

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BINARY = os.path.join(ROOT, "target/debug/pombo-correio-app")
DRIVER = shutil.which("tauri-driver") or os.path.expanduser("~/.cargo/bin/tauri-driver")
DRIVER_PORT = 4444
NATIVE_PORT = 4445
APP_PORT = 53318
CLI = os.path.join(ROOT, "target/release/pombo")
with open(os.path.join(ROOT, "net/src/data_dir.rs"), encoding="utf-8") as source:
    SET_ASIDE = re.search(r'pub const SET_ASIDE: &str = "([^"]+)";', source.read()).group(1)


def listening(port):
    """Someone listens on `localhost` (Vite may listen on IPv6 only)."""
    for family, kind, _, _, address in socket.getaddrinfo("localhost", port, type=socket.SOCK_STREAM):
        with socket.socket(family, kind) as s:
            if s.connect_ex(address) == 0:
                return True
    return False


def free(port, seconds=10):
    """Nobody listens on the port, after giving time to whoever is closing (the
    app or the previous session's driver)."""
    end = time.time() + seconds
    while listening(port) and time.time() < end:
        time.sleep(0.2)
    return not listening(port)


def wait_for(condition, seconds, what):
    end = time.time() + seconds
    while time.time() < end:
        value = condition()
        if value:
            return value
        time.sleep(0.2)
    raise AssertionError(f"after {seconds} s, still no {what}")


_built = False


def build():
    """The debug app with this tree's interface embedded, once per run."""
    global _built
    if _built:
        return
    r = subprocess.run(["npm", "run", "tauri", "build", "--", "--debug", "--no-bundle"],
                       cwd=os.path.join(ROOT, "ui"), stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)
    if r.returncode != 0:
        raise SystemExit(f"building the app failed:\n{r.stderr[-2000:]}")
    _built = True


_rule_set = False


def on_workspace_1():
    """On Hyprland, the test window opens silently on workspace 1, so it does
    not steal the screen from someone working on another. Only at run time
    (`hyprctl eval`): it goes away when Hyprland reloads and does not touch the
    configuration. Does nothing in other environments."""
    global _rule_set
    if _rule_set or not os.environ.get("HYPRLAND_INSTANCE_SIGNATURE") or not shutil.which("hyprctl"):
        return
    rule = 'hl.window_rule({ match = { class = "^pombo-correio-app$" }, workspace = "1 silent" })'
    subprocess.run(["hyprctl", "eval", rule], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    _rule_set = True


class App:
    """A WebDriver session with the app, in a data folder of its own."""

    def __init__(self, data=None, ready="Devices"):
        self.data = data or tempfile.mkdtemp(prefix="pombo-app.", dir="/var/tmp")
        self.ready = ready
        self.processes = []

    def __enter__(self):
        """A startup failure still stops the driver and the app."""
        try:
            return self._start()
        except BaseException:
            self.__exit__()
            raise

    def _start(self):
        """What the driver and the app write stays in the run's data folder
        (driver.log), to see why a session went down. Both tauri-driver and the
        WebKitWebDriver it starts must listen, or the session request drops
        halfway. The tabs on screen are the proof that the interface loaded."""
        self.session = None
        build()
        on_workspace_1()
        for port in (DRIVER_PORT, NATIVE_PORT):
            if not free(port):
                raise SystemExit(f"port {port} is taken (another tauri-driver?)")
        env = dict(os.environ, XDG_DATA_HOME=self.data)
        self.log = open(os.path.join(self.data, "driver.log"), "wb")
        self.processes.append(subprocess.Popen(
            [DRIVER, "--port", str(DRIVER_PORT), "--native-port", str(NATIVE_PORT)], env=env,
            stdout=self.log, stderr=subprocess.STDOUT, start_new_session=True))
        wait_for(lambda: listening(DRIVER_PORT) and listening(NATIVE_PORT), 20, "tauri-driver")
        caps = {"capabilities": {"alwaysMatch": {"tauri:options": {"application": BINARY}}}}
        self.session = self._request("POST", "/session", caps)["sessionId"]
        self.wait_text(self.ready, 30)
        return self

    def __exit__(self, *_):
        if self.session:
            try:
                self._request("DELETE", f"/session/{self.session}")
            except Exception:
                pass
        for p in reversed(self.processes):
            try:
                os.killpg(p.pid, 15)
            except ProcessLookupError:
                pass
            p.wait(timeout=10)

    def _request(self, method, path, body=None):
        """tauri-driver reuses its connection to WebKitWebDriver; if that one
        closed it meanwhile, the request fails **while being sent**
        ("SendRequest", in driver.log) and comes back as a dropped connection,
        without having reached the app. Repeating is safe."""
        data = json.dumps(body).encode() if body is not None else None
        request = urllib.request.Request(
            f"http://127.0.0.1:{DRIVER_PORT}{path}", data=data, method=method,
            headers={"Content-Type": "application/json"})
        for attempt in range(3):
            try:
                with urllib.request.urlopen(request, timeout=120) as r:
                    return json.load(r)["value"]
            except urllib.error.HTTPError as e:
                raise AssertionError(f"WebDriver {method} {path}: {e.read().decode()[:400]}") from None
            except (http.client.RemoteDisconnected, ConnectionResetError):
                if attempt == 2:
                    raise
                time.sleep(0.2)

    def _s(self, path, body=None, method="POST"):
        return self._request(method, f"/session/{self.session}{path}", body)

    def js(self, script, *args):
        """Runs `script` (a function body) in the window and returns the result."""
        return self._s("/execute/sync", {"script": script, "args": list(args)})

    def text(self):
        """The window's visible text."""
        return self.js("return document.body.innerText")

    def wait_text(self, text, seconds=10):
        return wait_for(lambda: text in self.text(), seconds, f"«{text}» on screen")

    def press(self, text, seconds=10):
        """Presses the enabled button whose text contains `text`.

        Through the DOM (`click()`), not WebDriver's native click: that one,
        now and then, brought WebKitWebDriver down halfway ("connection
        reset"), and the run fell over without anything failing in the app.
        What is being tested is the interface, not the mouse."""
        xpath = f"//button[contains(normalize-space(.), {json.dumps(text, ensure_ascii=False)}) and not(@disabled)]"
        click = """const b = document.evaluate(arguments[0], document, null,
                   XPathResult.FIRST_ORDERED_NODE_TYPE, null).singleNodeValue;
                   if (!b) return false; b.click(); return true;"""
        wait_for(lambda: self.js(click, xpath), seconds, xpath)

    def type(self, label, text, exact=False):
        """Types into the field whose label contains `label` (or is it, with
        `exact`: «Group 1» is also contained in «Group 12»).

        Through the DOM, like `press`: the value and the `input` event, which
        is what Svelte listens to. WebDriver's native typing sometimes did not
        reach the field."""
        r = json.dumps(label, ensure_ascii=False)
        condition = f"normalize-space(.)={r}" if exact else f"contains(normalize-space(.), {r})"
        xpath = f"//*[@id=//label[{condition}]/@for]"
        write = """const c = document.evaluate(arguments[0], document, null,
                   XPathResult.FIRST_ORDERED_NODE_TYPE, null).singleNodeValue;
                   if (!c) return false;
                   c.value = arguments[1];
                   c.dispatchEvent(new Event('input', { bubbles: true }));
                   return c.value === arguments[1];"""
        wait_for(lambda: self.js(write, xpath, text), 10, xpath)


failures = 0


def check(ok, text):
    global failures
    print(f"  {'ok' if ok else 'FAILED'}: {text}")
    failures += 0 if ok else 1


def family_run():
    print("== create the family in the app")
    with App() as app:
        app.press("Family")
        app.wait_text("No family yet")
        app.press("Create family")
        app.wait_text("Write this code on paper")
        groups = app.js("return [...document.querySelectorAll('.groups code')].map(c => c.textContent)")
        check(len(groups) == 14 and all(len(g) == 5 for g in groups), "the code has 14 groups of 5")
        app.press("I wrote it down")
        asked = app.js("return [...document.querySelectorAll('label[for^=group-]')]"
                       ".map(l => +l.textContent.replace(/\\D/g, ''))")
        app.type(f"Group {asked[0]}", groups[asked[0] - 1], exact=True)
        app.type(f"Group {asked[1]}", "00000", exact=True)
        app.press("Confirm")
        app.wait_text("does not match")
        check(True, "a wrong group does not pass")
        app.type(f"Group {asked[1]}", groups[asked[1] - 1].lower(), exact=True)
        app.press("Confirm")
        app.wait_text("Also in an encrypted file")
        check(not any(g in app.text() for g in groups), "the code is no longer on screen")
        app.press("Create family")
        app.wait_text("Admins", 30)
        text = app.text()
        check("this device" in text, "this device is an admin")
        check("Valid for 90 more days" in text, "the list is valid for 90 days")
        check(os.path.exists(os.path.join(app.data, "pt.pombo.correio", "admin-key")),
              "the admin key was saved (in the run's folder)")
        app.press("365 days")
        app.wait_text("changed the validity to 365 days")
        check(True, "changing the validity shows up in the log")
        check("the root appointed" in app.text(), "the log shows the founding")
        shutil.rmtree(app.data, ignore_errors=True)

    print("== a broken family.json stays visible")
    data = tempfile.mkdtemp(prefix="pombo-app.", dir="/var/tmp")
    os.makedirs(os.path.join(data, "pt.pombo.correio"))
    with open(os.path.join(data, "pt.pombo.correio", "family.json"), "w") as f:
        f.write("garbage")
    with App(data) as app:
        app.wait_text("Family needs attention")
        check(True, "the warning shows outside the tab")
        app.press("Family")
        disabled = app.js("return [...document.querySelectorAll('button')]"
                          ".find(b => b.textContent.includes('Create family'))?.disabled")
        check(disabled is True, "it does not allow creating over it")
    shutil.rmtree(data, ignore_errors=True)


def family_in_cli(data):
    """Creates a family with `pombo` in `data`, answering the groups it asks
    for (without a root file). The code comes in several columns per line:
    «   1 ABCDE    8 FGHIJ»."""
    p = subprocess.Popen([CLI, "--data", data, "family", "create"], stdin=subprocess.PIPE,
                         stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    output = ""

    def expect(pattern):
        nonlocal output
        end = time.time() + 30
        while not (m := re.search(pattern, output)):
            if time.time() > end:
                raise AssertionError(f"pombo never got to «{pattern}»: {output[-300:]}")
            if select.select([p.stdout], [], [], 0.2)[0]:
                output += os.read(p.stdout.fileno(), 4096).decode()
        return m

    question = r"type group (\d+) \(empty gives up\): $"
    groups = None
    for _ in range(2):
        n = int(expect(question).group(1))
        if groups is None:
            lines = re.findall(r"^ +\d+ [0-9A-Z]{5}(?: |$).*", output, re.M)
            groups = re.findall(r"[0-9A-Z]{5}", " ".join(lines))[:14]
            assert len(groups) == 14, f"pombo showed {len(groups)} groups"
        output = ""
        p.stdin.write(f"{groups[n - 1]}\n".encode())
        p.stdin.flush()
    p.stdin.close()
    assert p.wait(timeout=30) == 0, f"pombo did not create the family: {output[-300:]}"


def invitation_run():
    """An admin `pombo` invites the app, which accepts through the card. With
    the app port taken, another app (maybe the real one) would receive the
    invitation, so the run is skipped."""
    print("== join the family by invitation")
    if not os.path.exists(CLI):
        print(f"  ({CLI} missing: run skipped)")
        return
    if not free(APP_PORT):
        print(f"  (port {APP_PORT} is taken by another app: run skipped)")
        return
    admin = tempfile.mkdtemp(prefix="pombo-admin.", dir="/var/tmp")
    try:
        family_in_cli(admin)
        with App() as app:
            app.press("Settings")
            app_number = wait_for(lambda: re.search(r"\d{5}(?: \d{5}){5}", app.text()), 10, "the app's number").group(0)
            wait_for(lambda: listening(APP_PORT), 20, "the app's receiver")
            target = f"127.0.0.1:{APP_PORT}"
            r = subprocess.run([CLI, "--data", admin, "family", "enroll", target, "--confirm", app_number],
                               capture_output=True, text=True, timeout=60)
            check("invitation was delivered" in r.stdout, "pombo enrolled and invited the app")
            app.wait_text("invited this device to the family")
            admin_number = subprocess.run([CLI, "--data", admin, "identity"], capture_output=True,
                                          text=True).stdout.split(": ")[-1].strip()
            check(admin_number in app.text(), "the card shows the inviter's number")
            check(re.search(r"Family [0-9a-f]{16}, invitation from admin «", app.text()) is not None,
                  "the card shows the family and the admin who signed")
            check(re.search(r"», list of \d{4}-\d{2}-\d{2}\.", app.text()) is not None,
                  "the card shows the list's date")
            app.press("It matches: join")
            app.wait_text("Admins", 20)
            check("this device" in app.text(), "the app joined and shows up as a member")
            check(os.path.exists(os.path.join(app.data, "pt.pombo.correio", "family-root")),
                  "the app pinned the root")
            shutil.rmtree(app.data, ignore_errors=True)
    finally:
        shutil.rmtree(admin, ignore_errors=True)


def migration_run():
    """An identity from an earlier format is set aside on start with what depended on
    it; the window has to say so (on Android there is no terminal to read it from)."""
    print("== an identity from an older version: the window says it was set aside")
    data = tempfile.mkdtemp(prefix="pombo-app.", dir="/var/tmp")
    old = os.path.join(data, "pt.pombo.correio")
    os.makedirs(old)
    with open(os.path.join(old, "identity"), "wb") as f:
        f.write(os.urandom(64) + b"Older")
    with open(os.path.join(old, "family.json"), "w") as f:
        f.write("{}")
    with App(data) as app:
        app.wait_text("earlier version", 30)
        check(True, "the notice about the old identity is on screen")
        check(os.path.exists(os.path.join(old, "identity" + SET_ASIDE)), "the old identity was set aside")
        check(os.path.exists(os.path.join(old, "family.json" + SET_ASIDE)), "the old family was set aside")


def broken_identity_run():
    """An identity that cannot be read used to abort the app before any window
    (AUD-P3); now the window opens and says what to do, and nothing is touched."""
    print("== an identity that cannot be read: the window says so")
    data = tempfile.mkdtemp(prefix="pombo-app.", dir="/var/tmp")
    folder = os.path.join(data, "pt.pombo.correio")
    os.makedirs(folder)
    broken = b"POMBO-ID\x04" + b"\xaa" * 100
    path = os.path.join(folder, "identity")
    with open(path, "wb") as f:
        f.write(broken)
    with App(data, ready="cannot be read"):
        check(True, "the window explains that the identity cannot be read")
    with open(path, "rb") as f:
        check(f.read() == broken, "the broken identity was left as it was")


if __name__ == "__main__":
    family_run()
    migration_run()
    broken_identity_run()
    invitation_run()
    print("\nALL GOOD" if failures == 0 else f"\n{failures} checks failed")
    sys.exit(1 if failures else 0)
