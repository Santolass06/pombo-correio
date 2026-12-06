#!/usr/bin/env python3
"""Drives the real app from the command line, one step per call; the session
stays open between calls, so each change ends in proof on screen.

    python3 -I scripts/app.py start [--data DIR]   # builds, opens the app, keeps the session
    python3 -I scripts/app.py press "Família"      # presses the button with that text
    python3 -I scripts/app.py type "Nome" "Sala"   # types into the field with that label
    python3 -I scripts/app.py wait "Ainda não há"  # waits for a text on screen
    python3 -I scripts/app.py snapshot             # what a person sees: headings, buttons, fields, notices
    python3 -I scripts/app.py screenshot prova.png # the window, as an image
    python3 -I scripts/app.py stop

The features, how to reach each one and what proves it: plan/features.md.
"""
import base64
import json
import os
import signal
import subprocess
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import drive

STATE = "/var/tmp/pombo-app-session.json"

SNAPSHOT = """
const seen = el => !!(el.offsetWidth || el.offsetHeight || el.getClientRects().length);
const text = el => (el.innerText || el.value || el.getAttribute('aria-label') || '').trim().replace(/\\s+/g, ' ');
const out = [];
for (const el of document.querySelectorAll('h1,h2,h3,[role=tab],button,label,input,select,textarea,[role=alert],[role=status],dialog[open]')) {
  if (!seen(el)) continue;
  const tag = el.getAttribute('role') || el.tagName.toLowerCase();
  const state = [el.disabled ? 'disabled' : '', el.getAttribute('aria-selected') === 'true' ? 'selected' : ''].filter(Boolean).join(',');
  out.push(`${tag}${state ? ' (' + state + ')' : ''}: ${text(el)}`);
}
return out.join('\\n');
"""


class Remote(drive.App):
    def __init__(self, state):
        super().__init__(state["data"])
        self.session = state["session"]


def load():
    if not os.path.exists(STATE):
        raise SystemExit("no session: python3 -I scripts/app.py start")
    with open(STATE) as f:
        return json.load(f)


def start(data=None):
    if os.path.exists(STATE):
        stop()
    app = drive.App(data)
    app.__enter__()
    with open(STATE, "w") as f:
        json.dump({"session": app.session, "data": app.data, "pids": [p.pid for p in app.processes]}, f)
    print(f"session open; data in {app.data}")


def stop():
    state = load()
    try:
        Remote(state)._request("DELETE", f"/session/{state['session']}")
    except Exception:
        pass
    for pid in reversed(state["pids"]):
        try:
            os.killpg(pid, signal.SIGTERM)
        except ProcessLookupError:
            pass
    os.remove(STATE)
    print("session closed")


def main(argv):
    if not argv or argv[0] in ("-h", "--help"):
        print(__doc__)
        return
    command, args = argv[0], argv[1:]
    if command == "start":
        start(args[1] if args[:1] == ["--data"] else None)
    elif command == "stop":
        stop()
    else:
        app = Remote(load())
        if command == "press":
            app.press(args[0])
        elif command == "type":
            app.type(args[0], args[1])
        elif command == "wait":
            app.wait_text(args[0], int(args[1]) if len(args) > 1 else 10)
        elif command == "text":
            print(app.text())
        elif command == "snapshot":
            print(app.js(SNAPSHOT))
        elif command == "screenshot":
            png = base64.b64decode(app._s("/screenshot", method="GET"))
            with open(args[0], "wb") as f:
                f.write(png)
            print(f"{args[0]}: {len(png)} bytes")
        else:
            raise SystemExit(f"unknown command: {command} (see --help)")


if __name__ == "__main__":
    main(sys.argv[1:])
