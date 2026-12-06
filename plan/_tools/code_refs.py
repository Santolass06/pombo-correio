#!/usr/bin/env python3
"""Fails if code or scripts cite a plan/ file that does not exist.

    python3 -I plan/_tools/code_refs.py

Comments cite designs as `plan/sprints/s07/tidying.md`; a rename in plan/
without fixing the comment would leave it pointing nowhere. A bare file name
right after a cited path (`... tidying.md and tidying-review.md`) is read in
the same folder. Standard library only.
"""
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
CITE = re.compile(r"plan/[\w./-]+\.md")
SIBLING = re.compile(r"(plan/[\w./-]+/)[\w-]+\.md((?:,? (?:and|e) |, )([\w-]+\.md))+")


def cited(text):
    out = set(CITE.findall(text))
    for m in SIBLING.finditer(text):
        for name in re.findall(r"(?:and|e|,) ([\w-]+\.md)", m.group(0)):
            out.add(m.group(1) + name)
    return out


def main():
    files = subprocess.run(["git", "ls-files", "*.rs", "*.ts", "*.svelte", "*.kt", "*.sh", "*.py", "*.yml"],
                           cwd=ROOT, capture_output=True, text=True, check=True).stdout.split()
    broken = []
    for f in files:
        if f.startswith("plan/"):
            continue
        for ref in cited((ROOT / f).read_text(encoding="utf-8", errors="replace")):
            if not (ROOT / ref).is_file():
                broken.append(f"{f}: {ref}")
    for b in broken:
        print(b)
    print(f"{len(files)} files, {len(broken)} citations to plan/ that do not exist")
    sys.exit(1 if broken else 0)


if __name__ == "__main__":
    assert cited("see plan/sprints/s07/tidying.md and tidying-review.md):") == {
        "plan/sprints/s07/tidying.md", "plan/sprints/s07/tidying-review.md"}
    assert cited("// nothing here") == set()
    main()
