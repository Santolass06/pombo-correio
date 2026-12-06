#!/usr/bin/env python3
"""Pitfalls already paid for, turned into checks (plan/pitfalls.md).

Each guard reads the tree and names the line that repeats the mistake. Run
from the repository root:

    python3 -I scripts/guards.py              # check the tree
    python3 -I scripts/guards.py --self-test  # each guard against good and bad samples

Standard library only.
"""
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
RUST = ["core", "net", "cli", "ui/src-tauri/src"]
SKIP = {"target", "node_modules", "gen", "fuzz", ".git"}


def files(dirs, exts):
    for d in dirs:
        for base, subdirs, names in os.walk(os.path.join(ROOT, d)):
            subdirs[:] = [s for s in subdirs if s not in SKIP]
            for n in names:
                if n.endswith(exts):
                    yield os.path.join(base, n)


def bytes_over_ipc(path, text):
    """File bytes never cross the Tauri IPC: it serializes to JSON and
    collapses. The Rust side owns the file; the WebView gets events."""
    problems = []
    if path.endswith(".rs"):
        for m in re.finditer(r"#\[tauri::command[^\]]*\]", text):
            signature = text[m.end():text.find("{", m.end())]
            if re.search(r"Vec<u8>|\[u8\b|\bBytes\b|ByteBuf", signature):
                line = text.count("\n", 0, m.start()) + 1
                problems.append(f"{line}: a Tauri command takes or returns bytes")
    else:
        for i, line in enumerate(text.splitlines(), 1):
            if re.search(r"\b(Uint8Array|ArrayBuffer|readFile|readBinaryFile)\b", line):
                problems.append(f"{i}: file bytes in the WebView")
    return problems


def tokio_flavor(path, text):
    """Tokio tests run multi-threaded: on one thread the task that fires a
    cancellation starves, and the test turns flaky."""
    return [
        f"{i}: #[tokio::test] without flavor = \"multi_thread\""
        for i, line in enumerate(text.splitlines(), 1)
        if "#[tokio::test" in line and "multi_thread" not in line
    ]


def fixed_sleeps_in_tests(path, text):
    """Tests wait for what happens, not for a fixed time: a fixed sleep is
    the timer workaround that gets copied (common::Events::until for an event,
    common::eventually for a condition)."""
    if os.sep + "common" + os.sep in path:
        return []
    return [
        f"{i}: a fixed sleep in a test"
        for i, line in enumerate(text.splitlines(), 1)
        if re.search(r"\bsleep\(", line) and not line.lstrip().startswith("//")
    ]


def comments(path, text):
    """Code carries no comments: they go stale and stop nothing. A reason
    goes into a name, a test, a lint message or an #[expect(..., reason)];
    only `// SAFETY:` stays, beside an unsafe block."""
    problems = []
    in_block = False
    for i, line in enumerate(text.splitlines(), 1):
        s = line.strip()
        if in_block:
            in_block = "*/" not in s and "-->" not in s
            continue
        if s.startswith(("/*", "<!--")):
            in_block = "*/" not in s and "-->" not in s
            problems.append(f"{i}: a comment")
        elif s.startswith("//"):
            if not s.startswith("// SAFETY:"):
                problems.append(f"{i}: a comment")
        else:
            m = re.search(r"\s//\s", line)
            if m and all(line[: m.start()].count(q) % 2 == 0 for q in "\"'`") and "://" not in line[m.start() - 6 : m.start() + 3]:
                problems.append(f"{i}: a comment at the end of the line")
    return problems


def freed_ports_in_tests(path, text):
    """A port freed to be "closed" is taken by the next test that binds port 0
    in parallel; reserve it with a TcpSocket bound and not listening."""
    problems = []
    for i, line in enumerate(text.splitlines(), 1):
        if re.search(r"drop\(\w*listener\w*\)", line) or re.search(r"let port = \{", line):
            problems.append(f"{i}: a port freed for reuse")
    return problems


def tmp_in_memory(path, text):
    """`/tmp` is tmpfs (memory): temporary folders go to `/var/tmp`."""
    problems = []
    for i, line in enumerate(text.splitlines(), 1):
        if line.lstrip().startswith(("#", "//")):
            continue
        if re.search(r"[\"'\s=(]/tmp(/|\b)", line):
            problems.append(f"{i}: /tmp written out")
        if path.endswith(".sh") and re.search(r"\bmktemp\b", line) and not re.search(r"/var/tmp|\$TMPDIR|--tmpdir", line):
            problems.append(f"{i}: mktemp without a folder (defaults to /tmp)")
        if path.endswith(".py") and re.search(r"tempfile\.mk(d)?temp\(", line) and "dir=" not in line:
            problems.append(f"{i}: tempfile without dir= (defaults to /tmp)")
    return problems


def named_checks_exist(table):
    """Every check plan/pitfalls.md names exists where it says: a renamed
    test must not leave a pitfall guarded only on paper."""
    problems = []
    for i, line in enumerate(table.splitlines(), 1):
        if not line.startswith("|") or "Trava-a" in line or line.startswith("|---"):
            continue
        guard = line.rstrip(" |").rsplit("|", 1)[-1]
        names = re.findall(r"`([^`]+)`", guard)
        is_path = lambda n: "/" in n or re.fullmatch(r"[\w.-]+\.(toml|rs|py|sh|md)", n)
        paths = [n for n in names if is_path(n)]
        if not paths:
            problems.append(f"{i}: names no file")
        for p in paths:
            if not os.path.exists(os.path.join(ROOT, p)):
                problems.append(f"{i}: {p} does not exist")
        texts = [open(os.path.join(ROOT, p), encoding="utf-8").read() for p in paths if os.path.isfile(os.path.join(ROOT, p))]
        for n in names:
            if not is_path(n) and not any(re.search(rf"\b{re.escape(n)}\b", t) for t in texts):
                problems.append(f"{i}: {n} is not in {', '.join(paths)}")
    return problems


GUARDS = [
    (bytes_over_ipc, ["ui/src-tauri/src"], (".rs",)),
    (bytes_over_ipc, ["ui/src"], (".ts", ".svelte")),
    (tokio_flavor, RUST, (".rs",)),
    (tmp_in_memory, RUST + ["scripts"], (".rs", ".sh", ".py")),
    (fixed_sleeps_in_tests, ["net/tests", "cli/tests", "core/tests"], (".rs",)),
    (comments, RUST + ["core/tests", "net/tests", "cli/tests"], (".rs",)),
    (freed_ports_in_tests, ["net/tests", "cli/tests", "core/tests"], (".rs",)),
    (comments, ["ui/src", "ui/tests"], (".ts", ".svelte")),
]


def self_test():
    command = '#[tauri::command]\nfn read(path: String) -> Result<Vec<u8>, String> {\n'
    assert bytes_over_ipc("x.rs", command)
    assert not bytes_over_ipc("x.rs", '#[tauri::command]\nfn send(path: String) -> Result<(), String> {\n')
    assert bytes_over_ipc("x.ts", "const b = new Uint8Array(4);")
    assert not bytes_over_ipc("x.ts", 'invoke("send_file", { file })')
    assert tokio_flavor("x.rs", "#[tokio::test]\nasync fn t() {}")
    assert not tokio_flavor("x.rs", '#[tokio::test(flavor = "multi_thread")]')
    assert tmp_in_memory("x.rs", 'let d = PathBuf::from("/tmp/x");')
    assert tmp_in_memory("x.sh", "D=$(mktemp -d)")
    assert not tmp_in_memory("x.sh", "D=$(mktemp -d /var/tmp/pombo.XXXXXX)")
    assert tmp_in_memory("x.py", 'd = tempfile.mkdtemp(prefix="p.")')
    assert not tmp_in_memory("x.py", 'd = tempfile.mkdtemp(prefix="p.", dir="/var/tmp")')
    assert not tmp_in_memory("x.sh", "# /tmp is tmpfs")
    assert fixed_sleeps_in_tests("net/tests/x.rs", "    sleep(Duration::from_millis(200)).await;")
    assert not fixed_sleeps_in_tests("net/tests/common/mod.rs", "    tokio::time::sleep(window).await;")
    assert comments("x.rs", "    // why this is fine")
    assert comments("x.rs", "let a = 1; // why")
    assert not comments("x.rs", "        // SAFETY: before any thread")
    assert not comments("x.rs", 'let url = "http://x"; let y = 2;')
    assert comments("x.svelte", "<!-- a note -->")
    assert freed_ports_in_tests("x.rs", "    drop(tcp_listener);")
    assert not freed_ports_in_tests("x.rs", "    reserved.bind(addr).unwrap();")
    good = "| a | `lan_beats_tailscale` em `net/src/discovery.rs` |"
    assert not named_checks_exist(good)
    assert named_checks_exist("| a | `gone_test` em `net/src/discovery.rs` |")
    assert named_checks_exist("| a | `x` em `net/src/nowhere.rs` |")
    print("guards: self-test ok")


def main():
    if "--self-test" in sys.argv:
        self_test()
        return
    failures = 0
    for guard, dirs, exts in GUARDS:
        for path in files(dirs, exts):
            if os.path.abspath(path) == os.path.abspath(__file__) or path.endswith(".fixture.ts"):
                continue
            with open(path, encoding="utf-8") as f:
                text = f.read()
            for problem in guard(path, text):
                failures += 1
                print(f"{os.path.relpath(path, ROOT)}:{problem}  ({guard.__doc__.split(':')[0].strip()})")
    for table in ("plan/pitfalls.md", "plan/features.md"):
        with open(os.path.join(ROOT, table), encoding="utf-8") as f:
            for problem in named_checks_exist(f.read()):
                failures += 1
                print(f"{table}:{problem}  (a named check is missing)")
    if failures:
        print(f"\n{failures} guards failed (plan/pitfalls.md, plan/features.md)")
        sys.exit(1)
    print("guards: no pitfall repeated")


if __name__ == "__main__":
    main()
