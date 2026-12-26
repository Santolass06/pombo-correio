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
import subprocess

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
RUST = ["core", "net", "relay", "cli", "web", "ui/src-tauri/src"]
TESTS = ["core/tests", "net/tests", "relay/tests", "cli/tests"]
SKIP = {"target", "node_modules", "generated", "build", "fuzz", ".git"}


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


def unchecked_key_removal(path, text):
    """A test that removes a JSON field checks it was there: a field renamed
    later otherwise turns the test into one that removes nothing and proves
    nothing (S7e: a test removed `pedidos_vistos` long after it became
    `seen_requests`). Wrap the removal in `assert!(… .is_some())`."""
    return [
        f"{i}: a JSON field removed without checking it was there"
        for i, line in enumerate(text.splitlines(), 1)
        if re.search(r"\.remove\(\s*\"[^\"]+\"\s*\)", line) and "as_object_mut" in line and "assert" not in line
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


def gradle_comments(path, text):
    """Our Gradle scripts carry no comments either; tauri.*.gradle.kts is
    rewritten by the Tauri CLI on every build and stays as it writes it."""
    return [] if os.path.basename(path).startswith("tauri.") else comments(path, text)


def script_comments(path, text):
    """Scripts carry no comments either: a shell script explains itself in its
    --help text (HELP heredoc), a Python one in its docstrings."""
    if path.endswith(".py"):
        import io
        import tokenize
        try:
            tokens = list(tokenize.generate_tokens(io.StringIO(text).readline))
        except (tokenize.TokenError, SyntaxError):
            return []
        return [f"{t.start[0]}: a comment" for t in tokens
                if t.type == tokenize.COMMENT and not (t.start[0] == 1 and t.string.startswith("#!"))]
    problems = []
    end = None
    for i, line in enumerate(text.splitlines(), 1):
        if end is not None:
            if line.strip() == end:
                end = None
            continue
        if i == 1 and line.startswith("#!"):
            continue
        code = re.sub(r"'[^']*'|\"(?:[^\"\\]|\\.)*\"", "", line)
        if re.match(r"\s*#", code) or re.search(r"\s#(\s|$)", code):
            problems.append(f"{i}: a comment")
        heredoc = re.search(r"<<-?\s*['\"]?(\w+)['\"]?", line)
        if heredoc:
            end = heredoc.group(1)
    return problems


def freed_ports_in_tests(path, text):
    """A port freed to be "closed" is taken by the next test that binds port 0
    in parallel; reserve it with a TcpSocket bound and not listening."""
    problems = []
    for i, line in enumerate(text.splitlines(), 1):
        if re.search(r"drop\(\w*listener\w*\)", line) or re.search(r"let port = \{", line):
            problems.append(f"{i}: a port freed for reuse")
    return problems


def hurried_sends_in_tests(path, text):
    """A busy disk held one fsync for 3.9 s, and an offer makes several: with
    the real 10 s deadline a sound test fails. Send with
    common::send_patiently or common::send_source_patiently."""
    return [
        f"{i}: a send with the real deadlines"
        for i, line in enumerate(text.splitlines(), 1)
        if re.search(r"\bsend::send(_source)?\(", line)
    ]


def signature_as_identifier(path, text):
    """One message has many valid hybrid signatures (hedged ML-DSA): never name
    a session, an entry or a cache by signature bytes; use a nonce the
    signature covers, or a hash of what is signed."""
    problems = []
    for i, line in enumerate(text.splitlines(), 1):
        if re.search(r"signature(\.bytes\(\)|\.0)?\s*\[[^\]]*\.\.", line) or re.search(r"(encode|hash|update)\(&?[\w.]*signature\b", line):
            problems.append(f"{i}: signature bytes used as a name")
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


def timers_outside_their_zone(path, text):
    """Timers and $effect need context to be right (cleanup, ordering): the
    interface uses only ui/src/lib/timing.ts (every, slot) and direct calls."""
    if path.endswith(os.path.join("lib", "timing.ts")):
        return []
    return [
        f"{i}: a timer or $effect outside ui/src/lib/timing.ts"
        for i, line in enumerate(text.splitlines(), 1)
        if re.search(r"\b(setTimeout|setInterval|clearTimeout|clearInterval)\b|\$effect\b", line)
    ]


LAYERS = {
    "core": ["pombo-correio-net", "pombo_correio_net", "pombo-correio-app", "pombo_app_lib", "tauri", "pombo-correio = ", "reqwest", "axum", "tokio"],
    "net": ["pombo-correio-app", "pombo_app_lib", "tauri", "pombo-relay", "pombo_relay"],
    "relay": ["pombo-correio-app", "pombo_app_lib", "tauri"],
    "cli": ["pombo-correio-app", "pombo_app_lib", "tauri"],
    "web": ["pombo-correio-net", "pombo_correio_net", "pombo-relay", "pombo_relay", "pombo-correio-app", "pombo_app_lib", "tauri", "tokio"],
    "ui/src": ["src-tauri"],
}


def crossed_layers(path, text):
    """Layers depend downwards only: core knows no network or interface, net
    and cli know no app, and the web interface reaches Rust only through
    invoke, never by importing src-tauri."""
    layer = next((l for l in sorted(LAYERS, key=len, reverse=True) if os.path.relpath(path, ROOT).startswith(l + os.sep)), None)
    if layer is None:
        return []
    problems = []
    for i, line in enumerate(text.splitlines(), 1):
        code = line.split("#", 1)[0] if path.endswith(".toml") else line
        if path.endswith(".toml") or re.match(r"\s*(use|import|extern crate)\b|.*\bfrom\s+[\"']", code):
            for banned in LAYERS[layer]:
                if re.search(rf"(^|[^\w-]){re.escape(banned)}($|[^\w-])", code):
                    problems.append(f"{i}: {layer} reaches {banned.strip(' =')}")
    return problems


def relay_in_clear(path, text):
    """The relay is reached only through net/src/relay_link.rs: it pins the
    relay's certificate to the identity the device confirmed. A URL to the
    relay built by hand would talk to it in clear (S8: every relay client was
    plain HTTP until 2026-12-19). Take a `relay_link::Link` and use its
    `client` and `base`."""
    if path.endswith("relay_link.rs") or "/tests/" in path:
        return []
    return [
        f"{i}: a relay reached in clear, outside relay_link"
        for i, line in enumerate(text.splitlines(), 1)
        if "http://" in line and re.search(r"relay|pinned", line, re.I)
    ]


def named_checks_exist(table):
    """Every check plan/pitfalls.md names exists where it says: a renamed
    test must not leave a pitfall guarded only on paper."""
    problems = []
    for i, line in enumerate(table.splitlines(), 1):
        if not line.startswith("|") or "Locked by" in line or line.startswith("|---"):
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


PORTUGUESE_WORDS = (
    "não nao uma que com para pelo pela pelos pelas dos das ficheiro ficheiros aparelho aparelhos "
    "família familia já ainda quem onde tem está estão esse essa este esta isso outro outra novo nova "
    "depois antes agora cada nada aqui foi são também porque quando mas muito sempre nunca entre "
    "ligação recebe envia destino número segurança grava gravar lista raiz chave aviso erro falha "
    "dispositivo dispositivos receber enviar maquina linguagem "
    "membro membros revogado revogada falhou a_escutar escutar verdadeiro falso leitura alheio alheia pedido "
    "recebido recebida cancelado cancelada preso encravado terceiro intruso origem mudo teste telemovel portatil "
    "sala cozinha quarto pai mae filho filha irmao oferta por_aceitar aceitar progresso enviado enviada "
    "grande pequeno nome por-nome pediu bloco blocos tenho pasta dados parcial corrompido apagar estragado "
    "foto origem curto longo outro dois falhas errada botao mesmo principio envia trocado pendente encravado processos igual aceitou recusou lixo curta corrida revogar duas vezes vistos pedidos "
    "devia passou releitura fechada juntando"
).split()
PORTUGUESE = re.compile(
    r"[ãõçâêôàÃÕÇÂÊÔÀ]|[áéíóú]\w|\w[áéíóú]|(?<![\w.\-/:'])(" + "|".join(PORTUGUESE_WORDS) + r")(?![\w:]|-\d|\.(?!(?:bin|jpg|png|txt|json|pdf|exe)\b)\w)",
    re.I,
)
OLD_SIGNING_NAMES = re.compile(r"([`\"])(assinatura\.properties|ficheiro|senha|alcunha)\1")
COMPATIBILITY_NAMES = re.compile(
    r"\b(identidade|recebidos|familia|destinos|aceites|administracao|nome-dispositivo|sem-localizacao|partilha-pendente|pombo_rececao|pedidos_vistos)(\.json)?\b"
)


INLINE_CODE = re.compile(r"`[^`]+`")
PORTUGUESE_EXACT = re.compile(r"pedidos-juntando", re.I)


CATALOGUES = ("ui/src/lib/portuguese.ts", "ui/src-tauri/gen/android/app/src/main/res/values-pt/strings.xml")


def portuguese(path, text):
    """Everything in the repository is in English: code, tests, test data,
    texts the user reads, plan/ and the scripts. The old data folder names
    (identidade, familia, ...) stay, since they are read for compatibility;
    in Markdown, a name of the time quoted as inline code is history, not prose.
    The two translation catalogues are the only place for Portuguese."""
    if (os.path.relpath(path, ROOT) if os.path.isabs(path) else path) in CATALOGUES:
        return []
    quoted = INLINE_CODE if path.endswith(".md") else OLD_SIGNING_NAMES
    return [
        f"{i}: Portuguese"
        for i, line in enumerate(text.splitlines(), 1)
        if PORTUGUESE.search(COMPATIBILITY_NAMES.sub("", quoted.sub("", line)))
        or PORTUGUESE_EXACT.search(quoted.sub("", line))
    ]


ENGLISH_COMMITS_SINCE = "07a205a"


def portuguese_commit(message):
    """Commit messages are in English: the S7c history up to the S7c merge
    (`07a205a`) stays as it was written, since rewording it would rewrite what
    the reviews cite."""
    return [
        f"{i}: Portuguese in the commit message"
        for i, line in enumerate(message.splitlines(), 1)
        if PORTUGUESE.search(COMPATIBILITY_NAMES.sub("", INLINE_CODE.sub("", line)))
    ]


TEST_NAME = re.compile(r"`(?:[\w:]+::)?([a-z]+(?:_[a-z0-9]+){3,})`")


def decisions_cite_real_tests(table):
    """Every test plan/decisions.md cites as evidence exists in the code: a
    renamed test must not leave a decision proven only on paper."""
    code = "".join(
        open(p, encoding="utf-8").read()
        for p in files(RUST + ["scripts"], (".rs", ".py"))
        if os.path.abspath(p) != os.path.abspath(__file__)
    )
    with open(__file__, encoding="utf-8") as f:
        code += "".join(re.findall(r"^def (\w+)\(", f.read(), re.M))
    return [f"{name} is cited but no longer exists" for name in sorted(set(TEST_NAME.findall(table))) if name not in code]


def commit_messages():
    known = subprocess.run(["git", "-C", ROOT, "merge-base", "--is-ancestor", ENGLISH_COMMITS_SINCE, "HEAD"], capture_output=True)
    if known.returncode != 0:
        return []
    log = subprocess.run(
        ["git", "-C", ROOT, "log", "--format=%h%x00%B%x1e", f"{ENGLISH_COMMITS_SINCE}..HEAD"],
        capture_output=True, text=True, check=True,
    ).stdout
    found = []
    for record in filter(None, (r.strip() for r in log.split("\x1e"))):
        commit, message = record.split("\x00", 1)
        found += [f"commit {commit}:{problem}" for problem in portuguese_commit(message)]
    return found


KOTLIN = "ui/src-tauri/gen/android/app/src/main/java"
ANDROID = "ui/src-tauri/gen/android/app"
EVERYWHERE = ["core", "net", "relay", "cli", "web", "ui/src", "ui/tests", "ui/src-tauri", "scripts", "plan", "design", ".github"]
EVERY_TEXT = (".lean", ".rs", ".ts", ".js", ".mjs", ".svelte", ".py", ".sh", ".ps1", ".md", ".kt", ".kts", ".toml", ".json", ".yml", ".html", ".tla", ".cfg", ".xml", ".css")

GUARDS = [
    (bytes_over_ipc, ["ui/src-tauri/src"], (".rs",)),
    (bytes_over_ipc, ["ui/src"], (".ts", ".svelte")),
    (tokio_flavor, RUST, (".rs",)),
    (tmp_in_memory, RUST + ["scripts"], (".rs", ".sh", ".py")),
    (signature_as_identifier, RUST, (".rs",)),
    (fixed_sleeps_in_tests, TESTS, (".rs",)),
    (comments, RUST, (".rs",)),
    (unchecked_key_removal, RUST, (".rs",)),
    (freed_ports_in_tests, TESTS, (".rs",)),
    (hurried_sends_in_tests, TESTS, (".rs",)),
    (comments, ["ui/src", "ui/tests"], (".ts", ".svelte")),
    (comments, ["web"], (".js", ".mjs", ".html")),
    (timers_outside_their_zone, ["ui/src"], (".ts", ".svelte")),
    (crossed_layers, ["core", "net", "relay", "cli", "web"], (".rs", "Cargo.toml")),
    (relay_in_clear, ["net/src", "cli/src", "ui/src-tauri/src"], (".rs",)),
    (crossed_layers, ["ui/src"], (".ts", ".svelte")),
    (portuguese, EVERYWHERE, EVERY_TEXT),
    (script_comments, ["scripts"], (".py", ".sh")),
    (comments, [KOTLIN], (".kt",)),
    (gradle_comments, [ANDROID], (".kts",)),
    (portuguese, [KOTLIN], (".kt",)),
    (portuguese, [ANDROID], ("AndroidManifest.xml", "build.gradle.kts")),
    (portuguese, ["."], ("AGENTS.md", "README.md", "SECURITY.md", "RUNNING.md", "clippy.toml", "deny.toml", "Cargo.toml")),
]


def uncovered_members(cargo_toml):
    """Every crate of the workspace is in RUST and TESTS: a crate added later
    is otherwise checked by no guard (S8: relay/ was left out of every list)."""
    members = re.search(r"^members\s*=\s*\[(.*?)\]", cargo_toml, re.M | re.S)
    names = re.findall(r'"([^"]+)"', members.group(1)) if members else []
    return [
        f" the crate {m} is not in RUST in scripts/guards.py"
        for m in names
        if not any(r == m or r.startswith(m + "/") for r in RUST)
    ] + [
        f" the crate {m} has tests that are not in TESTS in scripts/guards.py"
        for m in names
        if os.path.isdir(os.path.join(ROOT, m, "tests")) and m + "/tests" not in TESTS
    ]


NOT_MUTATED = {
    "cli": "a thin terminal over net, held by its end-to-end tests",
    "ui/src-tauri": "the bridge to the interface, held by the interface tests and the driven app",
}


def unmutated_members(cargo_toml, test_sh, package_of):
    """Every crate is in the mutation run of scripts/test.sh, or in NOT_MUTATED with why:
    a crate added later is otherwise never mutated (S8: relay/ was left out)."""
    members = re.search(r"^members\s*=\s*\[(.*?)\]", cargo_toml, re.M | re.S)
    names = re.findall(r'"([^"]+)"', members.group(1)) if members else []
    return [
        f" the crate {m} is not in the mutation run (-p {package_of(m)} in scripts/test.sh) nor in NOT_MUTATED"
        for m in names
        if m not in NOT_MUTATED and f"-p {package_of(m)} " not in test_sh and f"-p {package_of(m)}\n" not in test_sh
    ]


def package_name(member):
    with open(os.path.join(ROOT, member, "Cargo.toml"), encoding="utf-8") as f:
        found = re.search(r'^name\s*=\s*"([^"]+)"', f.read(), re.M)
    return found.group(1) if found else member


def self_test():
    assert relay_in_clear("net/src/send.rs", 'let relay = format!("http://{}", pinned.address);')
    assert not relay_in_clear("net/src/relay_link.rs", 'format!("http://{}", pinned.address)')
    assert not relay_in_clear("net/src/send.rs", 'let base = format!("http://{destination}");')
    assert unmutated_members('members = ["core", "x"]', "cargo mutants -p core-pkg ", lambda m: m + "-pkg")
    assert not unmutated_members('members = ["core", "cli"]', "cargo mutants -p core-pkg ", lambda m: m + "-pkg")
    assert uncovered_members('members = ["core", "newcrate"]')
    assert not uncovered_members('members = ["core", "ui/src-tauri"]')
    assert decisions_cite_real_tests("held by `a_test_that_was_never_written_anywhere`")
    assert portuguese_commit("S7c: envelope X-Wing, identidade v4 e oferta assinada")
    assert portuguese("ui/src/lib/texts.ts", 'no: "Não enviar"') and portuguese("x/ui/src/lib/portuguese.ts", 'no: "Não enviar"')
    assert not any(portuguese(c, 'no: "Não enviar"') for c in CATALOGUES) and all(os.path.isfile(os.path.join(ROOT, c)) for c in CATALOGUES)
    assert portuguese("x.rs", 'let p = dir.join("origem.bin");') and portuguese("x.rs", 'dir("falhas-x")')
    assert portuguese("x.rs", '"devia ser recusado"') and portuguese("x.rs", '"o impostor passou"')
    assert portuguese("x.rs", 'Receiver::new("releitura")') and portuguese("x.rs", 'Receiver::new("fechada")')
    assert portuguese("x.rs", 'dir("pedidos-juntando")')
    assert not portuguese("x.rs", 'g.remove("pedidos_vistos")')
    assert not portuguese("x.sh", "am force-stop com.google.android.documentsui")
    assert not portuguese("x.md", "receber-1, enviar-9 (the audit's own finding names)")
    assert not portuguese_commit("The old `identidade` file is set aside\n\nCo-Authored-By: Claude")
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
    assert signature_as_identifier("x.rs", "let session = hex::encode(&offer.signature[..16]);")
    assert signature_as_identifier("x.rs", "h.update(&entry.signature.bytes()[..]);")
    assert signature_as_identifier("x.rs", "let id = blake3::hash(&self.signature);")
    assert not signature_as_identifier("x.rs", "let session = offer.session();")
    assert not signature_as_identifier("x.rs", "Some((kept, _)) if kept.signature.bytes() <= candidate.0.signature.bytes() => {}")
    assert fixed_sleeps_in_tests("net/tests/x.rs", "    sleep(Duration::from_millis(200)).await;")
    assert not fixed_sleeps_in_tests("net/tests/common/mod.rs", "    tokio::time::sleep(window).await;")
    assert unchecked_key_removal("x.rs", '        g.as_object_mut().unwrap().remove("pedidos_vistos");')
    assert not unchecked_key_removal("x.rs", '        assert!(g.as_object_mut().unwrap().remove("seen_requests").is_some());')
    assert comments("x.rs", "    // why this is fine")
    assert comments("x.rs", "let a = 1; // why")
    assert not comments("x.rs", "        // SAFETY: before any thread")
    assert not comments("x.rs", 'let url = "http://x"; let y = 2;')
    assert comments("x.svelte", "<!-- a note -->")
    assert freed_ports_in_tests("x.rs", "    drop(tcp_listener);")
    assert hurried_sends_in_tests("net/tests/x.rs", "    send::send(&me, &path, addr)")
    assert not hurried_sends_in_tests("net/tests/x.rs", "    common::send_patiently(&me, &path, addr)")
    assert not freed_ports_in_tests("x.rs", "    reserved.bind(addr).unwrap();")
    assert timers_outside_their_zone("ui/src/App.svelte", "  const t = setInterval(f, 10);")
    assert timers_outside_their_zone("ui/src/lib/Family.svelte", "  $effect(() => refresh());")
    assert not timers_outside_their_zone(os.path.join(ROOT, "ui/src/lib/timing.ts"), "  const id = setInterval(tick, ms);")
    assert crossed_layers(os.path.join(ROOT, "core/Cargo.toml"), "pombo-correio-net = { workspace = true }")
    assert crossed_layers(os.path.join(ROOT, "core/src/x.rs"), "use pombo_correio_net::send;")
    assert crossed_layers(os.path.join(ROOT, "net/src/x.rs"), "use tauri::Manager;")
    assert crossed_layers(os.path.join(ROOT, "ui/src/x.ts"), 'import x from "../src-tauri/y";')
    assert not crossed_layers(os.path.join(ROOT, "net/Cargo.toml"), "pombo-correio-core = { workspace = true }")
    assert not crossed_layers(os.path.join(ROOT, "core/src/x.rs"), 'let s = "tokio is not imported here";')
    assert portuguese("x.rs", 'bail!("não consegui gravar");')
    assert portuguese("x.md", "Lido por um teste que falha")
    assert portuguese("x.rs", 'Identity::generate("Portátil")')
    assert not portuguese("x.rs", 'const OLD: &[&str] = &["identidade", "familia.json"];')
    assert not portuguese("x.rs", 'let long = "á".repeat(40);')
    assert not portuguese("x.rs", "fn deserialize<'de, D: serde::Deserializer<'de>>(d: D)")
    assert not portuguese("x.md", "See <https://github.com/x> for the list of devices.")
    assert not portuguese("x.md", "The old route `/transferencia` became `/transfer`.")
    assert not portuguese("build.gradle.kts", 'signingValue("file", "ficheiro")')
    assert portuguese("AndroidManifest.xml", 'android:value="Receber ficheiros"')
    assert portuguese("x.rs", 'const NO_NAME: &str = "dispositivo";')
    for escaped in ['Receiver::new("membro", x)', 'Event::Listening { .. } => "a_escutar"', '.unwrap_or_else(|| "recebido".into())',
                    'ExchangeRefusal::sign(x, b"pedido")', 'Identity::generate("encravado")', 'label "Pombo (teste)"']:
        assert portuguese("x.rs", escaped), escaped
    assert portuguese("x.md", "The old route was a transferência.")
    assert portuguese("x.rs", 'let route = `/transferência`;')
    assert gradle_comments("app/build.gradle.kts", "        // Android 8\n        minSdk = 26\n")
    assert not gradle_comments("app/tauri.build.gradle.kts", "// THIS IS AN AUTOGENERATED FILE.\n")
    assert script_comments("x.sh", "#!/bin/bash\nset -u # strict\n")
    assert script_comments("x.sh", "#!/bin/bash\n  # why\necho hi\n")
    assert not script_comments("x.sh", "#!/bin/bash\ncat <<'HELP'\n  x.sh   # usage\nHELP\necho '# not a comment' \"#nor\" $#\n")
    assert script_comments("x.py", "x = 1  # why\n")
    assert not script_comments("x.py", '#!/usr/bin/env python3\n"""Usage:\n    x.py   # explained\n"""\ns = "# text"\n')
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
    for cited in ("plan/decisions.md", "plan/threat-model.md"):
        with open(os.path.join(ROOT, cited), encoding="utf-8") as f:
            for problem in decisions_cite_real_tests(f.read()):
                failures += 1
                print(f"{cited}: {problem}  (a cited test is missing)")
    for problem in commit_messages():
        failures += 1
        print(f"{problem}  ({portuguese_commit.__doc__.split(':')[0].strip()})")
    with open(os.path.join(ROOT, "Cargo.toml"), encoding="utf-8") as f, open(os.path.join(ROOT, "scripts/test.sh"), encoding="utf-8") as t:
        for problem in unmutated_members(f.read(), t.read(), package_name):
            failures += 1
            print(f"Cargo.toml:{problem}  ({unmutated_members.__doc__.split(':')[0].strip()})")
    with open(os.path.join(ROOT, "Cargo.toml"), encoding="utf-8") as f:
        for problem in uncovered_members(f.read()):
            failures += 1
            print(f"Cargo.toml:{problem}  ({uncovered_members.__doc__.split(':')[0].strip()})")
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
