#!/usr/bin/env python3
"""Drives the app (Linux desktop) through WebDriver: presses buttons by their
text, types into fields, reads what is on screen. Proves the interface loaded
and does what it says, not just that the process started.

    python3 -I scripts/drive.py            # every run
    python3 -I scripts/drive.py relay      # only that one: asking, choices, family, migration, identity, invitation, relay, guests, language, setup

With POMBO_IN_FRONT=1 (Hyprland) the window takes the keyboard: only then are
the focus frame, the screenshots and "no notice while in front" looked at.

Uses `tauri-driver` (cargo install tauri-driver) and the system's
`WebKitWebDriver`; speaks the WebDriver protocol over HTTP, with no other
dependencies. First builds the app in debug **with the interface embedded**
(`tauri build --debug`): the `tauri dev` one loaded the interface of whoever
was on the Vite port, which could be another tree.
Each session has its own data folder (XDG_DATA_HOME) in /var/tmp: the app's
real data is never touched, and what arrives goes to a Downloads folder in there.

As a module, for other runs:

    with App() as app:
        app.open_family()
        app.wait_text("No family yet")
"""
import base64
import contextlib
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
import threading
import time
import urllib.request

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BINARY = os.path.join(ROOT, "target/debug/pombo-correio-app")
DRIVER = shutil.which("tauri-driver") or os.path.expanduser("~/.cargo/bin/tauri-driver")
DRIVER_PORT = 4444
NATIVE_PORT = 4445
APP_PORT = 53318
CLI = os.path.join(ROOT, "target/release/pombo")
RELAY = os.path.join(ROOT, "target/release/pombo-relay")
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


looks_for_updates = False


def looked_today(data):
    """The app believes it looked for updates today, so a run neither asks
    GitHub nor meets the card of a version that came out. `updates.py`, whose
    list is its own, turns `looks_for_updates` on."""
    folder = os.path.join(data, "pt.pombo.correio")
    os.makedirs(folder, mode=0o700, exist_ok=True)
    with open(os.path.join(folder, "last-look"), "wb"):
        pass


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

    made = set()

    def __init__(self, data=None, ready="Send", locale="en_US.UTF-8", first_time=False):
        self.data = data or tempfile.mkdtemp(prefix="pombo-app.", dir="/var/tmp")
        self.ready = ready
        self.locale = locale
        self.first_time = first_time
        App.made.add(self.data)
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
        config = os.path.join(self.data, "config")
        self.downloads = os.path.join(self.data, "downloads")
        for folder in (config, self.downloads):
            os.makedirs(folder, exist_ok=True)
        with open(os.path.join(config, "user-dirs.dirs"), "w") as f:
            f.write(f'XDG_DOWNLOAD_DIR="{self.downloads}"\n')
        if not looks_for_updates:
            looked_today(self.data)
        address = self._own_bus()
        env = dict(os.environ, DBUS_SESSION_BUS_ADDRESS=address, XDG_DATA_HOME=self.data, XDG_CONFIG_HOME=config, LANG=self.locale, LC_ALL=self.locale, LANGUAGE="")
        self.log = open(os.path.join(self.data, "driver.log"), "wb")
        self.processes.append(subprocess.Popen(
            [DRIVER, "--port", str(DRIVER_PORT), "--native-port", str(NATIVE_PORT)], env=env,
            stdout=self.log, stderr=subprocess.STDOUT, start_new_session=True))
        wait_for(lambda: listening(DRIVER_PORT) and listening(NATIVE_PORT), 20, "tauri-driver")
        caps = {"capabilities": {"alwaysMatch": {"tauri:options": {"application": BINARY}}}}
        self.session = self._request("POST", "/session", caps)["sessionId"]
        wait_for(self._past_the_setup, 30, f"«{self.ready}» on screen")
        self.come_to_front()
        return self

    def _own_bus(self):
        """A session bus of its own, without services: what the app notifies
        is read here and never pops up on the desktop of who runs this."""
        config = os.path.join(self.data, "bus.conf")
        with open(config, "w") as f:
            f.write('<busconfig><type>session</type><listen>unix:tmpdir=/var/tmp</listen>'
                    '<policy context="default"><allow send_destination="*" eavesdrop="true"/>'
                    '<allow eavesdrop="true"/><allow own="*"/></policy></busconfig>')
        bus = subprocess.Popen(["dbus-daemon", f"--config-file={config}", "--nofork", "--print-address=1"],
                               stdout=subprocess.PIPE, text=True, start_new_session=True)
        self.processes.append(bus)
        address = bus.stdout.readline().strip()
        self.notified_log = os.path.join(self.data, "notified.log")
        with open(self.notified_log, "wb") as log:
            self.processes.append(subprocess.Popen(
                ["dbus-monitor", "--address", address, "interface='org.freedesktop.Notifications',member='Notify'"],
                stdout=log, stderr=subprocess.STDOUT, start_new_session=True))
        return address

    def notified(self):
        """What the app asked the desktop to show, as `dbus-monitor` wrote it."""
        with open(self.notified_log, encoding="utf-8", errors="replace") as f:
            return f.read()

    def _past_the_setup(self):
        """A device that was never set up shows the summary first."""
        waiting = self.js("const b = document.getElementById('use-these'); if (b && !arguments[0]) b.click(); return !!b;", self.first_time)
        return waiting if self.first_time else self.ready in self.text()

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

    def in_front(self):
        """Whether the window has the keyboard. Without it WebKit draws neither
        frames nor the focus, so there are no screenshots either."""
        return self.js("return document.hasFocus()")

    def come_to_front(self):
        """Takes the keyboard, only when POMBO_IN_FRONT asks for it."""
        if os.environ.get("POMBO_IN_FRONT"):
            subprocess.run(["hyprctl", "dispatch", 'hl.dsp.focus({ window = "class:pombo-correio-app" })'], stdout=subprocess.DEVNULL)
            wait_for(self.in_front, 10, "window in front")

    def text(self):
        """The window's visible text."""
        return self.js("return document.body.innerText")

    def wait_text(self, text, seconds=10):
        try:
            return wait_for(lambda: text in self.text(), seconds, f"«{text}» on screen")
        except AssertionError as e:
            raise AssertionError(f"{e}; it shows:\n{self.text()}") from None

    def press(self, text, seconds=10, exact=False):
        """Presses the enabled button whose text contains `text` (or is it, with
        `exact`: «Yes» is also contained in «Yes, for ten minutes»).

        Through the DOM (`click()`), not WebDriver's native click: that one,
        now and then, brought WebKitWebDriver down halfway ("connection
        reset"), and the run fell over without anything failing in the app.
        What is being tested is the interface, not the mouse."""
        r = json.dumps(text, ensure_ascii=False)
        condition = f"normalize-space(.)={r}" if exact else f"contains(normalize-space(.), {r})"
        xpath = f"//button[{condition} and not(@disabled)]"
        click = """const b = document.evaluate(arguments[0], document, null,
                   XPathResult.FIRST_ORDERED_NODE_TYPE, null).singleNodeValue;
                   if (!b) return false; b.click(); return true;"""
        wait_for(lambda: self.js(click, xpath), seconds, xpath)

    def open_family(self):
        """The family's page, which is inside the settings."""
        self.press("Settings")
        self.press("My family")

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

    def switch(self, label, seconds=10):
        """Turns the switch whose label, or accessible name, contains `label`."""
        r = json.dumps(label, ensure_ascii=False)
        xpath = f"//input[@type='checkbox' and (contains(@aria-label, {r}) or ancestor::label[contains(normalize-space(.), {r})])]"
        click = """const c = document.evaluate(arguments[0], document, null,
                   XPathResult.FIRST_ORDERED_NODE_TYPE, null).singleNodeValue;
                   if (!c) return false; c.click(); return true;"""
        wait_for(lambda: self.js(click, xpath), seconds, xpath)

    def choose(self, label, value, seconds=10):
        """Chooses `value` in the list whose label is `label`."""
        r = json.dumps(label, ensure_ascii=False)
        pick = """const c = document.evaluate(arguments[0], document, null,
                  XPathResult.FIRST_ORDERED_NODE_TYPE, null).singleNodeValue;
                  if (!c) return false;
                  c.value = arguments[1];
                  c.dispatchEvent(new Event('change', { bubbles: true }));
                  return c.value === arguments[1];"""
        wait_for(lambda: self.js(pick, f"//select[@id=//label[normalize-space(.)={r}]/@for]", value), seconds, label)

    def audit(self, screen):
        """What would stop someone who sees badly or uses no mouse: contrast in
        both themes, names, sizes, headings, and text at twice the size."""
        problems = self.js(AUDIT)
        check(not problems, f"accessible: {screen}" + "".join(f"\n      {p}" for p in problems))

    def screenshot(self, name):
        """Saves the window in POMBO_SCREENSHOTS, when that folder is given."""
        folder = os.environ.get("POMBO_SCREENSHOTS")
        if folder and self.in_front():
            self._s("/execute/async", {"script": "requestAnimationFrame(() => requestAnimationFrame(arguments[0]))", "args": []})
            with open(os.path.join(folder, name + ".png"), "wb") as f:
                f.write(base64.b64decode(self._s("/screenshot", method="GET")))


AUDIT = r"""
const problems = new Set();
const seen = el => el.getClientRects().length > 0 && getComputedStyle(el).visibility !== 'hidden';
const parse = c => {
  const n = (c.match(/-?[\d.]+(?:e-?\d+)?%?/g) || []).map(parseFloat);
  const [r, g, b, a = 1] = c.startsWith('color(') ? [n[0] * 255, n[1] * 255, n[2] * 255, n[3]] : n;
  return [r, g, b, a];
};
const over = (top, under) => top.slice(0, 3).map((v, i) => v * top[3] + under[i] * (1 - top[3])).concat(1);
const behind = el => {
  const layers = [];
  for (let e = el; e; e = e.parentElement) layers.push(parse(getComputedStyle(e).backgroundColor));
  return layers.reverse().reduce((under, top) => top.length === 4 && top[3] > 0 ? over(top, under) : under, [255, 255, 255, 1]);
};
const light = c => {
  const [r, g, b] = c.map(v => (v / 255 <= 0.04045 ? v / 255 / 12.92 : ((v / 255 + 0.055) / 1.055) ** 2.4));
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
};
const contrast = (a, b) => { const [x, y] = [light(a), light(b)].sort((p, q) => q - p); return (x + 0.05) / (y + 0.05); };
const name = el => (el.getAttribute('aria-label')
  || (el.getAttribute('aria-labelledby') || '').split(' ').map(id => document.getElementById(id)?.textContent || '').join(' ').trim()
  || [...(el.labels || [])].map(l => l.textContent).join(' ') || (el.matches('button,a,summary') ? el.textContent : '')).trim().replace(/\s+/g, ' ');
const what = el => `${el.tagName.toLowerCase()} «${(name(el) || el.textContent.trim()).slice(0, 40)}»`;
const root = document.documentElement;
const before = [root.getAttribute('data-theme'), root.style.fontSize];
for (const theme of ['light', 'dark']) {
  root.setAttribute('data-theme', theme);
  const texts = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  while (texts.nextNode()) {
    const el = texts.currentNode.parentElement;
    if (!texts.currentNode.data.trim() || el.closest('script,style,option,:disabled') || !seen(el)) continue;
    const under = behind(el), ratio = contrast(over(parse(getComputedStyle(el).color), under), under);
    if (!(ratio >= 4.5)) problems.add(`${theme}: contrast ${ratio.toFixed(1)} in ${what(el)}`);
  }
}
const controls = [...document.querySelectorAll('button,input,select,textarea,a[href],summary')].filter(seen);
const names = new Set();
for (const el of controls) {
  if (!name(el)) problems.add(`no name: ${what(el)}`);
  if (el.tagName === 'BUTTON' && !el.disabled && names.has(name(el))) problems.add(`two buttons called «${name(el)}»`);
  if (el.tagName === 'BUTTON' && !el.disabled) names.add(name(el));
  if (!el.disabled && el.tabIndex < 0) problems.add(`not reachable by keyboard: ${what(el)}`);
  const box = (el.closest('label') || el).getBoundingClientRect();
  if (box.height < 24 || box.width < 24) problems.add(`too small to press: ${what(el)}`);
}
const headings = [...document.querySelectorAll('h1,h2,h3,h4')].filter(seen).map(h => +h.tagName[1]);
if (headings.filter(h => h === 1).length !== 1) problems.add('not one main heading');
headings.forEach((h, i) => { if (i && h > headings[i - 1] + 1) problems.add(`heading level skipped before h${h}`); });
for (const el of document.querySelectorAll('[aria-describedby],[aria-labelledby]'))
  for (const id of `${el.getAttribute('aria-describedby') || ''} ${el.getAttribute('aria-labelledby') || ''}`.trim().split(/\s+/))
    if (!document.getElementById(id)) problems.add(`points at #${id}, which is not there: ${what(el)}`);
if (!root.lang) problems.add('no language');
const app = document.querySelector('.app');
root.style.fontSize = '200%';
app.style.width = '412px';
const edge = app.getBoundingClientRect().right;
for (const el of app.querySelectorAll('*'))
  if (seen(el) && el.getBoundingClientRect().right > edge + 1) problems.add(`wider than a phone with text at 200%: ${what(el)}`);
app.style.width = '';
root.style.fontSize = before[1];
if (before[0] === null) root.removeAttribute('data-theme'); else root.setAttribute('data-theme', before[0]);
return [...problems];
"""

failures = 0


def check(ok, text):
    global failures
    print(f"  {'ok' if ok else 'FAILED'}: {text}")
    failures += 0 if ok else 1


def family_run():
    print("== create the family in the app")
    with App() as app:
        app.open_family()
        app.wait_text("No family yet")
        app.audit("no family")
        app.press("Create family")
        app.wait_text("Write this code on paper")
        groups = app.js("return [...document.querySelectorAll('.groups code')].map(c => c.textContent)")
        app.audit("the paper code")
        check(len(groups) == 14 and all(len(g) == 5 for g in groups), "the code has 14 groups of 5")
        app.press("I wrote it down")
        asked = app.js("return [...document.querySelectorAll('label[for^=group-]')]"
                       ".map(l => +l.textContent.replace(/\\D/g, ''))")
        app.audit("checking the paper")
        app.type(f"Group {asked[0]}", groups[asked[0] - 1], exact=True)
        app.type(f"Group {asked[1]}", "00000", exact=True)
        app.press("Confirm")
        app.wait_text("does not match")
        check(True, "a wrong group does not pass")
        app.type(f"Group {asked[1]}", groups[asked[1] - 1].lower(), exact=True)
        app.press("Confirm")
        app.wait_text("Also in an encrypted file")
        check(not any(g in app.text() for g in groups), "the code is no longer on screen")
        app.switch("Also save it in a file")
        app.audit("the encrypted file")
        app.switch("Also save it in a file")
        app.press("Create family")
        app.wait_text("Admins", 30)
        app.audit("the family")
        text = app.text()
        check("this device" in text, "this device is an admin")
        check("Valid for 90 more days" in text, "the list is valid for 90 days")
        check(os.path.exists(os.path.join(app.data, "pt.pombo.correio", "admin-key")),
              "the admin key was saved (in the run's folder)")
        app.press("365 days")
        app.wait_text("changed the validity to 365 days")
        check(True, "changing the validity shows up in the log")
        check("the root appointed" in app.text(), "the log shows the founding")
        if os.path.exists(RELAY):
            code = re.search(r"--family ([0-9a-f]{64})", app.text()).group(1)
            with Relay(os.path.join(app.data, "relay"), code) as relay:
                app.js("document.querySelector('summary').click(); return true;")
                app.wait_text("open TCP port 53912 in your router")
                check("rented server" in app.text(), "the app explains how to set up a relay, at home or on a rented server")
                app.type("Relay address", relay.address)
                app.press("Check")
                app.wait_text("Compare this number")
                check(relay.number in app.text(), "the app shows the relay's number, to compare")
                app.press("They match: use it")
                app.wait_text(f"At {relay.address}.")
                check(f"chose the relay at {relay.address}" in app.text(), "the family uses the relay, and the log says so")
                wait_for(lambda: os.path.exists(os.path.join(relay.dir, "keys.json")), 30, "the app's key at the relay")
                check(True, "the relay took the app's key: the app handed the family over")
                app.press("Stop using it")
                app.wait_text("None: a file only goes")
                check(True, "the family stops using the relay")
        shutil.rmtree(app.data, ignore_errors=True)

    print("== a broken family.json stays visible")
    data = tempfile.mkdtemp(prefix="pombo-app.", dir="/var/tmp")
    os.makedirs(os.path.join(data, "pt.pombo.correio"))
    with open(os.path.join(data, "pt.pombo.correio", "family.json"), "w") as f:
        f.write("garbage")
    with App(data) as app:
        app.wait_text("Family needs attention")
        check(True, "the warning shows outside the tab")
        app.open_family()
        app.wait_text("could not read")
        enabled = app.js("return [...document.querySelectorAll('button')]"
                         ".some(b => b.textContent.includes('Create family') && !b.disabled)")
        check(enabled is False, "it does not allow creating over it")
    shutil.rmtree(data, ignore_errors=True)


class Relay:
    """A real `pombo-relay` on a free port. `stop` and `start` again keep the
    port and the folder, like a relay whose computer restarted."""

    def __init__(self, folder, code, guests=False):
        self.dir, self.code, self.port, self.guests = folder, code, None, guests

    def __enter__(self):
        self.start()
        return self

    def __exit__(self, *_):
        self.stop()

    def start(self):
        with socket.socket() as s:
            s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            s.bind(("127.0.0.1", self.port or 0))
            self.port = s.getsockname()[1]
        self.address = f"127.0.0.1:{self.port}"
        self.process = subprocess.Popen([RELAY, "--dir", self.dir, "--port", str(self.port), "--listen", "127.0.0.1", "--not-announced", "--family", self.code,
                                         *(["--guests", "--public", self.address] if self.guests else [])],
                                        stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        for line in self.process.stdout:
            if "Safety number: " in line:
                self.number = line.split(": ")[1].strip()
                return
        raise AssertionError("the relay did not start")

    def stop(self):
        self.process.terminate()
        self.process.wait(timeout=20)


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
            app.open_family()
            app.audit("an invitation")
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


def joined_cli(admin, name, port):
    """A `pombo` in a folder of its own that joined the family of `admin`."""
    data = tempfile.mkdtemp(prefix=f"pombo-{name}.", dir="/var/tmp")
    receiving = subprocess.Popen([CLI, "--data", data, "receive", "--port", str(port), "--join", number_of(admin)],
                                 stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        wait_for(lambda: listening(port), 20, "the other device")
        r = subprocess.run([CLI, "--data", admin, "family", "enroll", f"127.0.0.1:{port}", "--confirm", number_of(data)],
                           capture_output=True, text=True, timeout=60)
        check("invitation was delivered" in r.stdout, f"{name} was enrolled")
        wait_for(lambda: os.path.exists(os.path.join(data, "family-root")), 20, f"{name} in the family")
    finally:
        receiving.terminate()
        receiving.wait()
    return data


def number_of(data):
    return subprocess.run([CLI, "--data", data, "identity"], capture_output=True, text=True).stdout.split(": ")[-1].strip()


def substitute_run():
    """A `pombo` asks to be an admin; the app hears of it in the exchange that
    follows a send, says so on every tab, names it the substitute, stops it and
    then makes it an admin. The 48 h themselves are covered by tests."""
    print("== an admin, a substitute, and stopping it")
    if not free(APP_PORT):
        print(f"  (port {APP_PORT} is taken by another app: run skipped)")
        return
    data = tempfile.mkdtemp(prefix="pombo-app.", dir="/var/tmp")
    phone = None
    try:
        mine = os.path.join(data, "pt.pombo.correio")
        os.makedirs(mine)
        family_in_cli(mine)
        phone = joined_cli(mine, "phone", 53977)
        with App(data) as app:
            app.press("Settings")
            wait_for(lambda: listening(APP_PORT), 20, "the app's receiver")
            asked = subprocess.run([CLI, "--data", phone, "family", "ask"], capture_output=True, text=True)
            check("Asked." in asked.stdout, "the phone asked to be an admin")
            file = os.path.join(phone, "note.txt")
            with open(file, "w") as f:
                f.write("hello")
            sending = subprocess.Popen([CLI, "--data", phone, "send", file, f"127.0.0.1:{APP_PORT}", "--confirm", number_of(mine)],
                                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            try:
                app.wait_text("wants to send", 20)
                app.press("Receive", exact=True)
                check(sending.wait(timeout=60) == 0, "the phone sent a file, and the lists were exchanged")
            finally:
                sending.kill()
                sending.wait()
            app.press("Settings")
            app.wait_text("asks to be an admin.", 20)
            check(True, "the app says so outside the family page")
            app.open_family()
            app.wait_text("There is no substitute")
            app.js("document.querySelector('button[aria-label^=\"Make substitute\"]').click(); return true;")
            app.wait_text("the substitute, with 7 days to wait")
            app.audit("a substitute on its way")
            app.screenshot("substitute")
            app.js("document.querySelector('button[aria-label^=\"Stop it\"]').click(); return true;")
            wait_for(lambda: "with 7 days to wait" not in app.text(), 10, "the naming stopped")
            check(True, "the admin stopped it")
            app.js("document.querySelector('button[aria-label^=\"Make admin\"]').click(); return true;")
            app.wait_text("applies in 48 h, unless someone cancels")
            check("is making" in app.text(), "promoting waits 48 h, and the log says who did it")
    finally:
        for folder in filter(None, (data, phone)):
            shutil.rmtree(folder, ignore_errors=True)


def suspended_run():
    """The app's device founds a family and enrolls a `pombo`; on screen it is
    suspended, shows since when and by whom, and lifted again."""
    print("== suspend a member and lift it")
    data = tempfile.mkdtemp(prefix="pombo-app.", dir="/var/tmp")
    tablet = None
    try:
        mine = os.path.join(data, "pt.pombo.correio")
        os.makedirs(mine)
        family_in_cli(mine)
        tablet = joined_cli(mine, "tablet", 53977)
        with App(data) as app:
            app.open_family()
            app.wait_text("Any member can suspend a device")
            app.js("document.querySelector('button[aria-label^=\"Suspend \"]').click(); return true;")
            app.wait_text("nothing is sent to it or received from it")
            app.audit("a suspended member")
            app.screenshot("suspended")
            r = subprocess.run([CLI, "--data", mine, "family", "status"], capture_output=True, text=True)
            check("Suspended since" in r.stdout, "pombo shows it too")
            app.js("document.querySelector('button[aria-label^=\"Lift the suspension\"]').click(); return true;")
            wait_for(lambda: "nothing is sent to it" not in app.text(), 10, "the suspension lifted")
            check(True, "the suspension was lifted")
            app.switch("Any member can suspend a device")
            app.wait_text("left suspending devices to admins")
            check(True, "the admin leaves suspending to admins, and the log says so")
    finally:
        for folder in filter(None, (data, tablet)):
            shutil.rmtree(folder, ignore_errors=True)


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
    shutil.rmtree(data, ignore_errors=True)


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
    with App(data, ready="cannot be read") as app:
        app.audit("an identity that cannot be read")
        check(True, "the window explains that the identity cannot be read")
    with open(path, "rb") as f:
        check(f.read() == broken, "the broken identity was left as it was")
    shutil.rmtree(data, ignore_errors=True)


def broken_family_run():
    """A family list that cannot be read stops every send and reception, since
    who was revoked is not known: the window says so and leaving is the way out."""
    print("== a family list that cannot be read: the window says so, and leaving is there")
    data = tempfile.mkdtemp(prefix="pombo-app.", dir="/var/tmp")
    folder = os.path.join(data, "pt.pombo.correio")
    os.makedirs(folder)
    path = os.path.join(folder, "family.json")
    with open(path, "wb") as f:
        f.write(b"junk")
    with App(data) as app:
        check(app.wait_text("nothing is sent or received"), "the window says that nothing passes")
        app.open_family()
        app.audit("a family list that cannot be read")
        app.press("Leave the family")
        app.press("Leave?")
        check(app.wait_text("Create"), "after leaving, a family can be created")
        check("nothing is sent or received" not in app.text(), "the warning is gone")
    kept = [n for n in os.listdir(folder) if n.startswith("family.json.left-")]
    check(len(kept) == 1, "the damaged list was kept beside")
    shutil.rmtree(data, ignore_errors=True)


def relay_run():
    """The app is a member and the admin, a `pombo`, is off: what the app sends
    waits at the relay. With the relay off too, the card waits by itself, also
    across closing the app, which later says that both were collected."""
    print("== send to a member that is off, through the family's relay")
    if not (os.path.exists(CLI) and os.path.exists(RELAY)):
        print(f"  ({CLI} or {RELAY} missing: run skipped)")
        return
    if not free(APP_PORT):
        print(f"  (port {APP_PORT} is taken by another app: run skipped)")
        return
    admin = tempfile.mkdtemp(prefix="pombo-admin.", dir="/var/tmp")

    def pombo(*args):
        return subprocess.run([CLI, "--data", admin, *args], capture_output=True, text=True, timeout=60).stdout

    def receiving():
        with socket.socket() as s:
            s.bind(("127.0.0.1", 0))
            port = s.getsockname()[1]
        return subprocess.Popen([CLI, "--data", admin, "receive", "--port", str(port)],
                                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    def send(app, path):
        app.js("""const invoke = window.__TAURI_INTERNALS__.invoke;
                  invoke('devices').then(all => invoke('send_file', { file: arguments[0], destination: all.find(d => d.away) }));""", path)

    receiver = None
    held = contextlib.ExitStack()
    try:
        family_in_cli(admin)
        code = re.search(r"--family ([0-9a-f]{64})", pombo("family", "status")).group(1)
        relay = held.enter_context(Relay(os.path.join(admin, "relay"), code))
        with App() as app:
            data = app.data
            pombo("family", "relay", relay.address, "--confirm", relay.number)
            app.press("Settings")
            number = wait_for(lambda: re.search(r"\d{5}(?: \d{5}){5}", app.text()), 10, "the app's number").group(0)
            wait_for(lambda: listening(APP_PORT), 20, "the app's receiver")
            pombo("family", "enroll", f"127.0.0.1:{APP_PORT}", "--confirm", number)
            app.wait_text("invited this device to the family")
            app.press("It matches: join")
            app.wait_text("Admins", 20)
            check(f"At {relay.address}." in app.text(), "the app learned the relay with the list")

            keys = os.path.join(relay.dir, "keys.json")
            receiver = receiving()
            wait_for(lambda: os.path.exists(keys) and len(json.load(open(keys))) == 2, 40, "both keys at the relay")
            receiver.terminate()
            receiver.wait(timeout=20)

            app.press("Send")
            app.wait_text("Away: the relay keeps it", 30)
            check(True, "the admin, which is off, shows as away")
            app.audit("a device that is away")
            app.screenshot("away")
            files = []
            for name in ("first.bin", "second.bin"):
                files.append(os.path.join(admin, name))
                with open(files[-1], "wb") as f:
                    f.write(os.urandom(700_000))
            send(app, files[0])
            app.wait_text("Kept at the relay: this device may be switched off", 40)
            check("first.bin" in app.text(), "the file is kept at the relay, and the card says so")

            unwanted = os.path.join(admin, "unwanted.bin")
            with open(unwanted, "wb") as f:
                f.write(os.urandom(700_000))
            deposits = os.path.join(relay.dir, "deposits")
            before = len(os.listdir(deposits))
            send(app, unwanted)
            wait_for(lambda: app.text().count("Kept at the relay: this device") == 2, 40, "the unwanted file at the relay")
            wait_for(lambda: app.js("""const b = document.querySelector('[aria-label="Cancel unwanted.bin"]');
                                       b?.click(); return !!b;"""), 10, "the button that cancels it")
            wait_for(lambda: len(os.listdir(deposits)) == before, 20, "the relay to let go of it")
            check("Cancelled" in app.text(), "cancelled while it waits at the relay: the card says so and the relay no longer has it")

            relay.stop()
            send(app, files[1])
            app.wait_text("Neither the device nor the relay answers", 40)
            check("Waiting" in app.text(), "with the relay off too, the card waits")

        with App(data) as app:
            app.press("Files")
            app.wait_text("Neither the device nor the relay answers", 40)
            check("first.bin" in app.text() and "Kept" in app.text(), "closed and opened again: one still waits, the other is still kept")
            relay.start()
            wait_for(lambda: app.text().count("Kept at the relay") == 2, 90, "the second file at the relay")
            check(True, "the relay came back and the send went on by itself")

        receiver = receiving()

        def arrived(path):
            there = os.path.join(admin, "received", os.path.basename(path))
            return os.path.exists(there) and open(there, "rb").read() == open(path, "rb").read()
        wait_for(lambda: all(map(arrived, files)), 60, "both files on the admin")
        check(not os.path.exists(os.path.join(admin, "received", "unwanted.bin")), "what was cancelled never arrives")
        check(True, "the admin came back and collected both, byte for byte")

        with App(data) as app:
            app.press("Files")
            wait_for(lambda: app.text().count("The other device collected it from the relay") == 2, 60, "both cards to say collected")
            check(True, "the app, opened again, says both were collected")
        shutil.rmtree(data, ignore_errors=True)
    finally:
        held.close()
        if receiver:
            receiver.terminate()
        shutil.rmtree(admin, ignore_errors=True)


def guests_run():
    """A link for somebody without the app: made, shown with its PIN, and
    cancelled. The file goes in by the command, since the window that picks it
    belongs to the system."""
    print("== a link for somebody without the app")
    if not (os.path.exists(CLI) and os.path.exists(RELAY)):
        print(f"  ({CLI} or {RELAY} missing: run skipped)")
        return
    if not free(APP_PORT):
        print(f"  (port {APP_PORT} is taken by another app: run skipped)")
        return
    admin = tempfile.mkdtemp(prefix="pombo-guests.", dir="/var/tmp")

    def pombo(*args):
        return subprocess.run([CLI, "--data", admin, *args], capture_output=True, text=True, timeout=60).stdout

    held = contextlib.ExitStack()
    receiver = None
    try:
        family_in_cli(admin)
        code = re.search(r"--family ([0-9a-f]{64})", pombo("family", "status")).group(1)
        relay = held.enter_context(Relay(os.path.join(admin, "relay"), code, guests=True))
        pombo("family", "relay", relay.address, "--confirm", relay.number)
        with App() as app:
            app.press("Settings")
            number = wait_for(lambda: re.search(r"\d{5}(?: \d{5}){5}", app.text()), 10, "the app's number").group(0)
            wait_for(lambda: listening(APP_PORT), 20, "the app's receiver")
            pombo("family", "enroll", f"127.0.0.1:{APP_PORT}", "--confirm", number)
            app.wait_text("invited this device to the family")
            app.press("It matches: join")
            app.wait_text("Admins", 20)
            receiver = subprocess.Popen([CLI, "--data", admin, "receive", "--port", "0"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            app.press("Send")
            app.wait_text("Make a link", 40)
            app.audit("the card that makes a link")
            app.screenshot("guests")

            path = os.path.join(admin, "holiday.bin")
            with open(path, "wb") as f:
                f.write(os.urandom(700_000))
            make = """const i = window.__TAURI_INTERNALS__; const [file, done] = [arguments[0], 'made'];
                      window[done] = null;
                      i.invoke('guest_make', { file, withPin: true, progress: '__CHANNEL__:' + i.transformCallback(() => {}) })
                        .then(m => window[done] = m, e => window[done] = { error: String(e) });"""

            def made():
                app.js(make, path)
                said = wait_for(lambda: app.js("return window.made;"), 30, "an answer about the link")
                return said if "pin" in said else None
            fresh = wait_for(made, 60, "the relay to know the family")
            check(re.fullmatch(r"\d{6}", fresh["pin"]), "the link comes with a PIN of six digits")
            app.press("Settings")
            app.press("Send")
            app.wait_text("holiday.bin", 20)
            link = app.js("return document.querySelector('input[readonly]').value;")
            check(link.startswith("https://") and "#" in link, "the link is on screen")
            check("Not opened yet" in app.text() and "Ends in 24 h" in app.text(), "it says it was not opened, and when it ends")
            app.audit("a link that waits")
            app.screenshot("guest-link")
            app.js("""document.querySelector('[aria-label="Cancel holiday.bin"]').click();""")
            wait_for(lambda: "holiday.bin" not in app.text(), 20, "the cancelled link to leave the list")
            check(True, "cancelled, it leaves the list")
    finally:
        held.close()
        if receiver:
            receiver.terminate()
        shutil.rmtree(admin, ignore_errors=True)


def asking_run():
    """A `pombo` sends to the app: the window asks about each file, and the
    answer reaches the sender. Then the simple mode, blocking and hiding."""
    print("== the app asks before a file arrives")
    if not os.path.exists(CLI):
        print(f"  ({CLI} missing: run skipped)")
        return
    if not free(APP_PORT):
        print(f"  (port {APP_PORT} is taken by another app: run skipped)")
        return
    other = tempfile.mkdtemp(prefix="pombo-other.", dir="/var/tmp")
    sends = []

    def send(name, *more):
        path = os.path.join(other, name)
        if not os.path.exists(path):
            with open(path, "wb") as f:
                f.write(os.urandom(300_000))
        p = subprocess.Popen([CLI, "--data", other, "send", path, f"127.0.0.1:{APP_PORT}", *more],
                             stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        sends.append(p)
        return p

    def seen():
        return subprocess.run([CLI, "--data", other, "devices"], capture_output=True, text=True, timeout=60).stdout

    try:
        with App() as app:
            received = app.downloads

            def there(name):
                path = os.path.join(received, name)
                return os.path.exists(path) and open(path, "rb").read() == open(os.path.join(other, name), "rb").read()

            app.press("Settings")
            number = wait_for(lambda: re.search(r"\d{5}(?: \d{5}){5}", app.text()), 10, "the app's number").group(0)
            mine = wait_for(lambda: re.search(r"Others see «(.+)»", app.text()), 10, "the app's name").group(1)
            wait_for(lambda: listening(APP_PORT), 20, "the app's receiver")
            app.type("Your name", "Ana")
            app.js("document.getElementById('person').dispatchEvent(new Event('change', { bubbles: true })); return true;")
            app.wait_text(f"Others see «Ana · {mine}»")
            mine = f"Ana · {mine}"
            wait_for(lambda: mine in seen(), 40, "the new name on the network")
            check(True, "a new name reaches the network without opening the app again")
            send("first.bin", "--confirm", number).wait(timeout=60)
            app.wait_text("Accept this device?")
            app.press("Accept")

            first = send("first.bin")
            app.wait_text("wants to send you «first.bin» (300 kB)", 30)
            app.screenshot("asked")
            if not app.in_front():
                wait_for(lambda: "wants to send you a file" in app.notified() and "first.bin" in app.notified(), 10, "a notice of the question")
                check(True, "away from the window, the desktop shows a notice")
            check(first.poll() is None and not os.path.exists(os.path.join(received, "first.bin")), "the app asks, and nothing arrived yet")
            app.press("No", exact=True)
            output = first.communicate(timeout=30)[0]
            check(first.returncode == 1 and "did not want this file" in output, "a no reaches the sender")
            check("first.bin»" not in app.text(), "the card goes")

            app.come_to_front()
            second = send("second.bin")
            app.wait_text("wants to send you «second.bin»", 30)
            if app.in_front():
                check("second.bin" not in app.notified(), "with the window in front, there is no notice")
            app.press("Receive", exact=True)
            check(second.wait(timeout=60) == 0 and there("second.bin"), "a yes lets it arrive by itself, byte for byte")

            given_up = send("third.bin")
            app.wait_text("wants to send you «third.bin»", 30)
            given_up.terminate()
            wait_for(lambda: "«third.bin»" not in app.text(), 70, "the card of a sender that left to go")
            check(True, "the card goes when the sender leaves")

            app.press("Settings")
            app.switch("Receive without asking")
            app.wait_text("Choose at least one device")
            app.js("document.querySelector('[aria-label^=\"Receive from\"]').click(); return true;")
            wait_for(lambda: app.js("return document.querySelector('[aria-label^=\"Receive from\"]').checked"), 10, "the device to be chosen")
            app.screenshot("simple")
            fourth = send("fourth.bin")
            check(fourth.wait(timeout=60) == 0 and there("fourth.bin"), "in the simple mode a chosen device is not asked about")

            app.press("Settings")
            app.press("Block")
            app.wait_text("Unblock")
            fifth = send("fifth.bin")
            output = fifth.communicate(timeout=60)[0]
            check(fifth.returncode == 1 and "did not want this file" in output and not there("fifth.bin"), "a blocked device delivers nothing")

            check(mine in seen(), "the other device sees this one on the network")
            app.switch("Hide from strangers")
            wait_for(lambda: mine not in seen(), 40, "the app to leave the network's list")
            check(True, "hidden, a stranger no longer sees it")

            app.press("Unblock")
            app.switch("Receive without asking")
            sixth = send("sixth.bin")
            app.wait_text("wants to send you «sixth.bin»", 30)
            app.press("Yes, for ten minutes")
            check(sixth.wait(timeout=60) == 0 and send("seventh.bin").wait(timeout=60) == 0 and there("sixth.bin") and there("seventh.bin"),
                  "a yes for ten minutes covers the next file too")
            app.press("Settings")
            app.press("Block")
            app.wait_text("Unblock")
        with App(app.data) as again:
            again.press("Settings")
            again.wait_text("Unblock")
            on = again.js("return [...document.querySelectorAll('input.switch')].filter(c => c.checked).map(c => c.getAttribute('aria-describedby'))")
            check(sorted(on) == ["hidden-body", "look_for_updates-body", "notices-body"], f"the choices survive closing the app: {on}")
        shutil.rmtree(app.data, ignore_errors=True)
    finally:
        for p in sends:
            if p.poll() is None:
                p.kill()
        shutil.rmtree(other, ignore_errors=True)


def replaced_run():
    """A device that was reinstalled shows another key under the same name: the
    window asks if it is the same one, and then the old key stops counting, to
    receive from and to send to."""
    print("== a reinstalled device takes the place of its old key")
    if not os.path.exists(CLI) or not free(APP_PORT):
        print(f"  ({CLI} missing or port {APP_PORT} taken: run skipped)")
        return
    folder = tempfile.mkdtemp(prefix="pombo-other.", dir="/var/tmp")
    path = os.path.join(folder, "note.bin")
    with open(path, "wb") as f:
        f.write(os.urandom(300_000))
    going = []

    def pombo(who, *args):
        p = subprocess.Popen([CLI, "--data", os.path.join(folder, who), *args], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        going.append(p)
        return p

    def send(who, *more):
        return pombo(who, "send", path, f"127.0.0.1:{APP_PORT}", *more).wait(timeout=60)

    def receiving(who, number):
        p = pombo(who, "receive", "--port", "0", "--accept", number)
        for line in p.stdout:
            if "port " in line:
                return line.rsplit("port ", 1)[1].strip()
        raise AssertionError(f"{who} did not start to receive")

    try:
        with App() as app:
            app.press("Settings")
            number = wait_for(lambda: re.search(r"\d{5}(?: \d{5}){5}", app.text()), 10, "the app's number").group(0)
            wait_for(lambda: listening(APP_PORT), 20, "the app's receiver")
            check(send("old", "--confirm", number) == 4, "a stranger is refused")
            app.wait_text("Accept this device?")
            check("reinstalled" not in app.text(), "with no older device of that name, nothing is said of one")
            app.press("Accept", exact=True)
            check(send("new", "--confirm", number) == 4, "another key with the same name is refused too")
            app.wait_text("They match: it is another device with that name")
            app.audit("a device that changed key")
            app.screenshot("replaced")
            app.press("They match: it is the same device, reinstalled")
            app.wait_text("Accepted")
            check(send("old") == 4, "the old key is a stranger again")
            app.wait_text("Accept this device?")
            app.press("Not now")

            def to(port):
                app.js("""window.__TAURI_INTERNALS__.invoke('send_file', { file: arguments[0],
                          destination: { name: 'other', address: '127.0.0.1:' + arguments[1], fingerprint: null, member: null, away: false } });""", path, port)

            def arrived(who):
                there = os.path.join(folder, who, "received", "note.bin")
                return os.path.exists(there) and open(there, "rb").read() == open(path, "rb").read()

            old_port, new_port = receiving("old", number), receiving("new", number)
            app.press("Send", exact=True)
            to(new_port)
            app.wait_text("Compare this number")
            app.press("They match: send")
            wait_for(lambda: arrived("new"), 30, "the file at the first")
            to(old_port)
            app.press("They match: it is the same device, reinstalled", 20)
            wait_for(lambda: arrived("old"), 30, "the file at the one that took its place")
            to(new_port)
            app.wait_text("They match: it is another device with that name", 20)
            check(True, "a destination whose place was taken is asked about again")
            app.press("Do not send")
        shutil.rmtree(app.data, ignore_errors=True)
    finally:
        for p in going:
            if p.poll() is None:
                p.kill()
        shutil.rmtree(folder, ignore_errors=True)


def choices_run():
    """Large files on mobile data (a file in the data folder says so, as the
    phone does), the folder for what arrives, and the space the app takes."""
    print("== mobile data, the folder and the space")
    if not os.path.exists(CLI):
        print(f"  ({CLI} missing: run skipped)")
        return
    if not free(APP_PORT):
        print(f"  (port {APP_PORT} is taken by another app: run skipped)")
        return
    other = tempfile.mkdtemp(prefix="pombo-other.", dir="/var/tmp")
    data = tempfile.mkdtemp(prefix="pombo-app.", dir="/var/tmp")
    folder = os.path.join(data, "pt.pombo.correio")
    old = os.path.join(folder, "received", "ab.partial")
    os.makedirs(os.path.dirname(old))
    with open(old, "wb") as f:
        f.write(bytes(5_000_000))
    os.utime(old, (time.time() - 3600,) * 2)
    marker = os.path.join(folder, "on-mobile-data")
    open(marker, "w").close()
    receiver = subprocess.Popen([CLI, "--data", other, "receive", "--port", "0"], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    try:
        port = next(m.group(1) for m in (re.search(r"port (\d+)", line) for line in receiver.stdout) if m)
        threading.Thread(target=receiver.stdout.read, daemon=True).start()
        big, small = (os.path.join(other, name) for name in ("big.bin", "small.bin"))
        for path, size in ((big, 100_000_000), (small, 1000)):
            with open(path, "wb") as f:
                f.truncate(size)
        with App(data) as app:
            def send(path):
                app.js("window.__TAURI_INTERNALS__.invoke('send_file', { file: arguments[0], destination: { name: 'Other', address: arguments[1], fingerprint: null } });",
                       path, f"127.0.0.1:{port}")
            send(big)
            app.wait_text("Send «big.bin» (100 MB) over mobile data?")
            app.screenshot("mobile")
            app.audit("the mobile data question")
            check(True, "a file of 100 MB asks first on mobile data")
            app.press("Do not send")
            send(small)
            app.wait_text("Nothing was sent yet. Compare")
            check("over mobile data" not in app.text(), "a small file does not ask")
            app.audit("comparing the number")
            app.press("Do not send")
            app.press("Settings")
            app.switch("Use mobile data without asking")
            send(big)
            app.wait_text("Nothing was sent yet. Compare")
            check("over mobile data" not in app.text(), "told not to ask, it does not")
            app.press("Do not send")

            app.wait_text("5.0 MB of that are files that stopped halfway")
            app.press("Delete unfinished files")
            app.wait_text("There is nothing to clear")
            check(not os.path.exists(old), "the space of unfinished files is cleared")

            chosen = os.path.join(other, "chosen")
            os.makedirs(chosen)
            app.js("window.__TAURI_INTERNALS__.invoke('choose_folder', { place: arguments[0] });", chosen)
            app.press("Files")
            app.press("Settings")
            app.wait_text(f"In {chosen}.")
            number = re.search(r"\d{5}(?: \d{5}){5}", app.text()).group(0)

            def deliver():
                return subprocess.Popen([CLI, "--data", other, "send", small, f"127.0.0.1:{APP_PORT}", "--confirm", number],
                                        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            deliver().wait(timeout=60)
            app.wait_text("Accept this device?")
            app.audit("a stranger asking")
            app.press("Accept")
            sending = deliver()
            app.wait_text("wants to send you «small.bin» (1.0 kB)", 30)
            app.audit("a file asking")
            app.press("Receive", exact=True)
            check(sending.wait(timeout=60) == 0 and os.path.exists(os.path.join(chosen, "small.bin")), "what arrives goes to the chosen folder")
            app.press("Files")
            app.audit("transfers")
        shutil.rmtree(data, ignore_errors=True)
    finally:
        receiver.terminate()
        receiver.wait(timeout=20)
        shutil.rmtree(other, ignore_errors=True)


def setup_run():
    """The first time, one screen says how it will work; and the whole app can
    be walked with the keyboard alone, with large text too."""
    print("== first time, keyboard and large text")
    with App(first_time=True) as app:
        def saved():
            with open(os.path.join(app.data, "pt.pombo.correio", "settings.json")) as f:
                return json.load(f)

        def key(value):
            app._s("/actions", {"actions": [{"type": "key", "id": "keys", "actions": [
                {"type": "keyDown", "value": value}, {"type": "keyUp", "value": value}]}]})

        def focused():
            return app.js("const e = document.activeElement; return [[...document.querySelectorAll('button:not(:disabled),input,select')].indexOf(e), getComputedStyle(e).outlineStyle, e.matches(':focus-visible')]")
        app.wait_text("This is how it will work")
        fonts = app.js("return [...document.fonts].filter(f => f.status === 'loaded').map(f => f.family.replaceAll('\"', '')).sort()")
        check(fonts == ["Fredoka", "Nunito"], f"the app's own letters are in use: {fonts}")
        app.audit("first time")
        app.screenshot("setup")
        app.type("What is your name?", "Ana")
        app.press("Use these")
        app.wait_text("On this network")
        now = saved()
        check(now["set_up"] and now["person"] == "Ana", "«use these» keeps the name")
        off = ("simple_mode", "mobile_data", "keep_receiving", "hidden", "without_asking", "folder")
        check(not any(now[k] for k in off), "and turns on nothing sensitive")
        app.audit("send")
        app.js("""document.querySelector('main').insertAdjacentHTML('beforeend', '<div id="bad"><button style="min-height:0;height:9px;padding:0"></button>'
                  + '<p style="color:#888;background:#999">grey</p><h4>deep</h4><div style="width:900px;height:1px">wide</div></div>')""")
        found = " ".join(app.js(AUDIT))
        check(all(p in found for p in ("no name", "too small", "contrast", "skipped", "wider")), "the audit itself finds what is wrong")
        app.js("document.getElementById('bad').remove()")
        app.press("Files")
        app.audit("no transfers")
        app.js("""for (const payload of [
                    { kind: 'offer', key: 'k', id: 'i', outgoing: true, from: 'x', safety_number: '1', file: 'holidays.mp4', size: 900000000, previous_name: null, resume: 0, total: 100 },
                    { kind: 'progress', key: 'k', done: 62, total: 100, bytes: 1, bytes_per_sec: 5000000 }])
                  window.__TAURI_INTERNALS__.invoke('plugin:event|emit', { event: 'pombo', payload });""")
        app.wait_text("62% · About 1 min left · 5.0 MB/s")
        app.audit("a file on its way")
        app.screenshot("flight")
        app.press("Settings")
        app.wait_text("Block a device")
        app.audit("settings")
        app.js("document.activeElement.blur(); window.scrollTo(0, 0);")
        controls = app.js("return document.querySelectorAll('button:not(:disabled),input,select').length")
        walked, unseen, shown = [], [], app.in_front()
        for _ in range(controls):
            key("\ue004")
            where, outline, visible = focused()
            walked.append(where)
            if shown and (outline == "none" or not visible):
                unseen.append(where)
        check(walked == list(range(controls)) and not unseen, f"Tab goes through all {controls} controls in order" + (" and shows where it is" if shown else " (the window is not in front: where it is was not looked at)") + (f": {walked} {unseen}" if walked != list(range(controls)) or unseen else ""))
        size = "return parseFloat(getComputedStyle(document.querySelector('.card-title')).fontSize)"
        small = app.js(size)
        theme = "return document.documentElement.getAttribute('data-theme')"
        app.switch("Large text")
        wait_for(lambda: app.js(size) > small * 1.3, 5, "larger text")
        app.screenshot("large")
        app.audit("large text")
        app.choose("Theme", "dark")
        wait_for(lambda: app.js(theme) == "dark", 5, "the dark theme")
        data = app.data
    with App(data) as app:
        app.press("Settings")
        app.wait_text("Block a device")
        check(app.js(size) > small * 1.3, "large text is remembered, and the first screen does not come back")
        check(app.js(theme) == "dark", "and so is the theme")
        app.choose("Theme", "system")
        wait_for(lambda: app.js(theme) is None, 5, "the system's theme")
    with App(first_time=True) as app:
        app.press("Customise")
        app.wait_text("Block a device")
        check(True, "«customise» opens the settings")


def language_run():
    """The app speaks the system's language, another when told to, and
    remembers it. The words come from the catalogue, the one place they are in."""
    print("== language")
    if "pt_PT.utf8" not in subprocess.run(["locale", "-a"], capture_output=True, text=True).stdout:
        print("  (the pt_PT locale is not installed: run skipped)")
        return
    with open(os.path.join(ROOT, "ui/src/lib/portuguese.ts"), encoding="utf-8") as f:
        catalogue = f.read()

    def word(before, name):
        return re.search(name + r': "([^"]+)"', catalogue[catalogue.index(before):]).group(1)
    send, settings = word("  tabs:", "send"), word("  tabs:", "settings")
    language, blocked = word("    language: {", "title"), word("    blocked: {", "title")
    with App(ready=send, locale="pt_PT.UTF-8") as app:
        app.press(settings)
        app.wait_text(blocked)
        app.screenshot("portuguese")
        check(app.js("return document.documentElement.lang") == "pt-PT", "a system in Portuguese gets the app in Portuguese")
        app.choose(language, "english")
        app.wait_text("Block a device")
        check(settings not in app.text() and app.js("return document.documentElement.lang") == "en", "told to, it changes at once to English")
        data = app.data
    with App(data, locale="pt_PT.UTF-8") as app:
        app.press("Settings")
        app.wait_text("Block a device")
        check(True, "and stays so when it opens again")
        app.choose("Language", "system")
        app.wait_text(blocked)
        check(True, "the system's language is one choice away")
        answer = app.js("return window.__TAURI_INTERNALS__.invoke('answer_ask', { id: 'none', answer: 'no' }).catch(String)")
        check("no longer waiting" in str(answer), "Rust answers in English, and only the screen translates")


RUNS = {"asking": asking_run, "choices": choices_run, "family": family_run, "migration": migration_run, "identity": broken_identity_run, "damaged_family": broken_family_run, "replaced": replaced_run,
        "invitation": invitation_run, "suspended": suspended_run, "substitute": substitute_run, "relay": relay_run, "guests": guests_run, "language": language_run, "setup": setup_run}


def finish(runs):
    """Runs them, deletes the data folders they made, and says how it went."""
    try:
        for run in runs:
            run()
    finally:
        for folder in App.made:
            shutil.rmtree(folder, ignore_errors=True)
    print("\nALL GOOD" if failures == 0 else f"\n{failures} checks failed")
    sys.exit(1 if failures else 0)


if __name__ == "__main__":
    finish([RUNS[name] for name in sys.argv[1:] or RUNS])
