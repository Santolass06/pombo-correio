#!/usr/bin/env python3
"""`pombo familia` num terminal a sério (um pseudo-terminal), o que os tubos do
`familia.sh` não provam: a palavra-passe não aparece no ecrã, o eco volta no
fim, e um Ctrl+C a meio sai com 130, devolve o eco e não grava nada.

    python3 -I scripts/terminal.py [BINARIO]

Só Linux/macOS (o `pty` não existe no Windows). Sai com 1 se algo falhar.
"""
import os
import pty
import re
import subprocess
import sys
import tempfile

RAIZ = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BINARIO = sys.argv[1] if len(sys.argv) > 1 else os.path.join(RAIZ, "target/release/pombo")
falhas = 0


def verifica(ok, texto):
    global falhas
    print(f"  {'ok' if ok else 'FALHOU'}: {texto}")
    falhas += 0 if ok else 1


class Terminal:
    """Um processo num pseudo-terminal, com o estado do eco no fim."""

    def __init__(self, comando):
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            # Depois do programa, o estado do terminal: `echo` ou `-echo`.
            os.execv("/bin/sh", ["sh", "-c", f'{comando}; echo "rc=$?"; stty -a'])
        self.saida = b""

    def espera(self, padrao):
        while not re.search(padrao, self.saida):
            try:
                bocado = os.read(self.fd, 4096)
            except OSError:
                bocado = b""
            if not bocado:
                raise AssertionError(f"não apareceu {padrao!r}; veio: {self.saida[-300:]!r}")
            self.saida += bocado
        return re.search(padrao, self.saida)

    def escreve(self, texto):
        os.write(self.fd, texto)

    def fim(self):
        m = self.espera(rb"rc=(\d+)")
        self.espera(rb"(^|\s)-?echo(\s|$)")
        depois = self.saida[m.end():]
        eco = re.search(rb"(^|\s)(-?echo)(\s|$)", depois).group(2)
        os.waitpid(self.pid, 0)
        return int(m.group(1)), eco == b"echo"


def confirmar_grupos(t):
    """Responde aos dois grupos que o `criar` pede, com o código que mostrou."""
    t.espera(rb"desiste\): $")
    grupos = re.findall(rb"\b\d+ ([0-9A-Z]{5})\b", t.saida)[:14]
    for vez in range(2):
        n = int(re.findall(rb"grupo (\d+) \(vazio", t.saida)[-1])
        t.saida = b""
        t.escreve(grupos[n - 1] + b"\n")
        if vez == 0:
            t.espera(rb"desiste\): $")


def main():
    d = tempfile.mkdtemp(prefix="pombo-terminal.", dir="/var/tmp")
    pombo = lambda dados: f"{BINARIO} --dados {d}/{dados}"

    print("== criar com ficheiro: a palavra-passe não aparece e o eco volta")
    t = Terminal(f"{pombo('a')} familia criar --ficheiro {d}/raiz.pombo")
    confirmar_grupos(t)
    sugerida = t.espera(rb"ficheiro\):\r?\n +([a-z-]+)\r?\n").group(1)
    t.espera(rb"sugerida\): $")
    t.saida = b""
    t.escreve(b"\n")
    t.espera(rb"vez: $")
    t.escreve(sugerida + b"\n")
    rc, eco = t.fim()
    verifica(rc == 0 and b"Fam\xc3\xadlia criada" in t.saida, f"família criada (rc={rc})")
    verifica(sugerida not in t.saida, "a palavra-passe escrita não aparece no ecrã")
    verifica(eco, "o eco voltou no fim")

    print("== Ctrl+C a meio da palavra-passe")
    t = Terminal(f"{pombo('b')} familia criar --ficheiro {d}/b.pombo")
    confirmar_grupos(t)
    t.espera(rb"sugerida\): $")
    t.escreve(b"\x03")
    rc, eco = t.fim()
    verifica(rc == 130, f"sai com 130 (rc={rc})")
    verifica(eco, "o eco voltou")
    nada = not any(os.path.exists(os.path.join(d, f)) for f in ("b/familia.json", "b/administracao", "b.pombo"))
    verifica(nada, "não ficou nada gravado")

    subprocess.run(["rm", "-rf", d], check=False)
    print("\nTUDO CERTO" if falhas == 0 else f"\n{falhas} verificações falharam")
    sys.exit(1 if falhas else 0)


if __name__ == "__main__":
    main()
