#!/usr/bin/env python3
"""Signs what the CI built and writes the list the apps read for updates.

    python3 -I scripts/release.py FOLDER --key ~/pombo-updates.key --notes "What changed"
    python3 -I scripts/release.py --self-test     # with a key made and thrown away

FOLDER holds the installers of the `tests` workflow, for every system
(`gh run download RUN --pattern 'pombo-installer-*' --dir FOLDER`). The private
key is read here, on its owner's machine, and never goes to GitHub: the CI
builds and does not sign. Each signature carries the version, and the app
refuses one that does not say what the list says. Nothing is published: it ends
by saying the command that does.

The key is made once, with a password, and kept as the paper root is, in two
places: `cd ui && npx tauri signer generate -w ~/pombo-updates.key`. What it
writes to `pombo-updates.key.pub` goes to `plugins.updater.pubkey` in
`ui/src-tauri/tauri.conf.json`.
"""
import argparse
import datetime
import json
import os
import subprocess
import sys
import tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
UI = os.path.join(ROOT, "ui")
RELEASES = "https://github.com/Santolass06/pombo-correio/releases/download"
INSTALLERS = {
    "_amd64.AppImage": ["linux-x86_64"],
    "_aarch64.AppImage": ["linux-aarch64"],
    "_x64-setup.exe": ["windows-x86_64"],
    "_universal.app.tar.gz": ["darwin-x86_64", "darwin-aarch64"],
}


def config():
    with open(os.path.join(UI, "src-tauri/tauri.conf.json"), encoding="utf-8") as f:
        return json.load(f)


def one_of_each(folder, version):
    """The installer of every system, of this version: a list that forgot one
    would leave those computers behind without a word."""
    names = [os.path.join(at, name) for at, _, files in os.walk(folder) for name in files]
    found = {}
    for ending in INSTALLERS:
        these = [n for n in names if os.path.basename(n) == f"Pombo-Correio_{version}{ending}"]
        if len(these) != 1:
            raise SystemExit(f"expected one Pombo-Correio_{version}{ending} in {folder}, found {len(these)}")
        found[ending] = these[0]
    return found


def sign(path, key, version, password=None):
    more = [] if password is None else ["-p", password]
    r = subprocess.run(["npx", "tauri", "signer", "sign", "-f", os.path.abspath(key), "--app-version", version, *more, os.path.abspath(path)],
                       cwd=UI, stdout=subprocess.DEVNULL)
    if r.returncode != 0:
        raise SystemExit(f"could not sign {path}")
    with open(path + ".sig", encoding="utf-8") as f:
        return f.read()


def release(folder, key, notes, public, version, password=None):
    with open(key + ".pub", encoding="utf-8") as f:
        if f.read().strip() != public.strip() or not public:
            raise SystemExit("this key is not the one the apps trust (plugins.updater.pubkey in tauri.conf.json)")
    platforms = {}
    for ending, path in one_of_each(folder, version).items():
        entry = {"url": f"{RELEASES}/v{version}/{os.path.basename(path)}", "signature": sign(path, key, version, password)}
        platforms.update({platform: entry for platform in INSTALLERS[ending]})
    listed = os.path.join(folder, "latest.json")
    with open(listed, "w", encoding="utf-8") as f:
        now = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
        json.dump({"version": version, "notes": notes, "pub_date": now, "platforms": platforms}, f, indent=2, ensure_ascii=False)
    return listed


def self_test():
    with tempfile.TemporaryDirectory(dir="/var/tmp") as here:
        key = os.path.join(here, "key")
        subprocess.run(["npx", "tauri", "signer", "generate", "--ci", "-p", "", "-w", key], cwd=UI, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        with open(key + ".pub", encoding="utf-8") as f:
            public = f.read()
        folder = os.path.join(here, "installers")
        os.makedirs(folder)

        def refused(public):
            try:
                release(folder, key, "n", public, "1.2.3", "")
            except SystemExit:
                return True
            return False

        for ending in INSTALLERS:
            assert refused(public), "a release without every system passed"
            with open(os.path.join(folder, f"Pombo-Correio_1.2.3{ending}"), "w") as f:
                f.write(ending)
        assert refused("another key") and refused(""), "a key the apps do not trust passed"
        with open(release(folder, key, "n", public, "1.2.3", ""), encoding="utf-8") as f:
            listed = json.load(f)
        assert sorted(listed["platforms"]) == sorted(p for all_of in INSTALLERS.values() for p in all_of)
        assert len({p["signature"] for p in listed["platforms"].values()}) == len(INSTALLERS)
    print("release: the self-test passed")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("folder", nargs="?")
    parser.add_argument("--key")
    parser.add_argument("--notes")
    parser.add_argument("--self-test", action="store_true")
    asked = parser.parse_args()
    if asked.self_test:
        return self_test()
    if not (asked.folder and asked.key and asked.notes):
        parser.error("FOLDER, --key and --notes are needed")
    of_the_app = config()
    version = of_the_app["version"]
    listed = release(asked.folder, os.path.expanduser(asked.key), asked.notes, of_the_app["plugins"]["updater"]["pubkey"], version)
    files = " ".join(f"'{p}'" for p in [*one_of_each(asked.folder, version).values(), listed])
    print(f"signed. To publish it:\n\n  gh release create v{version} --title 'Pombo-Correio {version}' --notes '...' {files}\n")


if __name__ == "__main__":
    sys.exit(main())
