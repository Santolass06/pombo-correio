#!/usr/bin/env python3
"""Conduz a app (desktop Linux) por WebDriver: carrega em botões pelo texto,
escreve em campos, lê o que está no ecrã. Prova que a interface carregou e
faz o que diz, e não só que o processo arrancou.

    python3 -I scripts/conduzir.py            # o ensaio da aba Família

Usa o `tauri-driver` (cargo install tauri-driver) e o `WebKitWebDriver` do
sistema; fala o protocolo WebDriver por HTTP, sem mais dependências. Corre o
binário debug da app, que carrega a interface do Vite (arranca-o se preciso).
Cada sessão tem a sua pasta de dados (XDG_DATA_HOME) em /var/tmp: os dados
verdadeiros da app nunca se tocam.

Como módulo, para outros ensaios:

    with App() as app:
        app.carregar("Família")
        app.espera_texto("Ainda não há família")
"""
import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import urllib.request

RAIZ = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BINARIO = os.path.join(RAIZ, "target/debug/pombo-correio-app")
DRIVER = shutil.which("tauri-driver") or os.path.expanduser("~/.cargo/bin/tauri-driver")
PORTA_DRIVER = 4444
PORTA_VITE = 5173


def a_ouvir(porta):
    """Alguém ouve em `localhost` (o Vite pode ouvir só em IPv6)."""
    for familia, tipo, _, _, endereco in socket.getaddrinfo("localhost", porta, type=socket.SOCK_STREAM):
        with socket.socket(familia, tipo) as s:
            if s.connect_ex(endereco) == 0:
                return True
    return False


def esperar(condicao, segundos, o_que):
    fim = time.time() + segundos
    while time.time() < fim:
        valor = condicao()
        if valor:
            return valor
        time.sleep(0.2)
    raise AssertionError(f"ao fim de {segundos} s, nada de {o_que}")


class App:
    """Uma sessão WebDriver com a app, numa pasta de dados só sua."""

    def __init__(self, dados=None):
        self.dados = dados or tempfile.mkdtemp(prefix="pombo-app.", dir="/var/tmp")
        self.processos = []

    # --- arranque ---

    def __enter__(self):
        try:
            return self._arrancar()
        except BaseException:
            # Sem isto, uma falha no arranque deixava o driver e a app vivos.
            self.__exit__()
            raise

    def _arrancar(self):
        self.sessao = None
        if not os.path.exists(BINARIO):
            raise SystemExit("falta o binário debug: cd ui && npm run tauri build -- --debug --no-bundle")
        if not a_ouvir(PORTA_VITE):
            self.processos.append(subprocess.Popen(
                ["npm", "run", "dev"], cwd=os.path.join(RAIZ, "ui"),
                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True))
            esperar(lambda: a_ouvir(PORTA_VITE), 60, "o Vite")
        if a_ouvir(PORTA_DRIVER):
            raise SystemExit(f"a porta {PORTA_DRIVER} está ocupada (outro tauri-driver?)")
        env = dict(os.environ, XDG_DATA_HOME=self.dados)
        self.processos.append(subprocess.Popen(
            [DRIVER, "--port", str(PORTA_DRIVER)], env=env,
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True))
        esperar(lambda: a_ouvir(PORTA_DRIVER), 20, "o tauri-driver")
        caps = {"capabilities": {"alwaysMatch": {"tauri:options": {"application": BINARIO}}}}
        self.sessao = self._pedir("POST", "/session", caps)["sessionId"]
        # A prova de que a interface carregou: as abas estão lá.
        self.espera_texto("Dispositivos", 30)
        return self

    def __exit__(self, *_):
        if self.sessao:
            try:
                self._pedir("DELETE", f"/session/{self.sessao}")
            except Exception:
                pass
        for p in reversed(self.processos):
            try:
                os.killpg(p.pid, 15)
            except ProcessLookupError:
                pass
            p.wait(timeout=10)

    def _pedir(self, metodo, caminho, corpo=None):
        dados = json.dumps(corpo).encode() if corpo is not None else None
        pedido = urllib.request.Request(
            f"http://127.0.0.1:{PORTA_DRIVER}{caminho}", data=dados, method=metodo,
            headers={"Content-Type": "application/json"})
        try:
            with urllib.request.urlopen(pedido, timeout=120) as r:
                return json.load(r)["value"]
        except urllib.error.HTTPError as e:
            raise AssertionError(f"WebDriver {metodo} {caminho}: {e.read().decode()[:400]}") from None

    def _s(self, caminho, corpo=None, metodo="POST"):
        return self._pedir(metodo, f"/session/{self.sessao}{caminho}", corpo)

    # --- o que se usa ---

    def js(self, script, *args):
        """Corre `script` (corpo de função) na janela e devolve o resultado."""
        return self._s("/execute/sync", {"script": script, "args": list(args)})

    def texto(self):
        """O texto visível da janela."""
        return self.js("return document.body.innerText")

    def espera_texto(self, texto, segundos=10):
        return esperar(lambda: texto in self.texto(), segundos, f"«{texto}» no ecrã")

    def _elemento(self, xpath, segundos=10):
        def achar():
            try:
                return self._s("/element", {"using": "xpath", "value": xpath})
            except AssertionError:
                return None
        el = esperar(achar, segundos, xpath)
        return next(iter(el.values()))

    def carregar(self, texto, segundos=10):
        """Carrega no botão ativo cujo texto contém `texto`."""
        xpath = f"//button[contains(normalize-space(.), {json.dumps(texto, ensure_ascii=False)}) and not(@disabled)]"
        self._s(f"/element/{self._elemento(xpath, segundos)}/click", {})

    def escrever(self, rotulo, texto):
        """Escreve no campo cujo rótulo contém `rotulo`."""
        xpath = (f"//*[@id=//label[contains(normalize-space(.), {json.dumps(rotulo, ensure_ascii=False)})]/@for]")
        el = self._elemento(xpath)
        self._s(f"/element/{el}/clear", {})
        self._s(f"/element/{el}/value", {"text": texto})


# --- O ensaio da aba Família ---------------------------------------------------

falhas = 0


def verifica(ok, texto):
    global falhas
    print(f"  {'ok' if ok else 'FALHOU'}: {texto}")
    falhas += 0 if ok else 1


def ensaio_familia():
    print("== criar a família pela app")
    with App() as app:
        app.carregar("Família")
        app.espera_texto("Ainda não há família")
        app.carregar("Criar família")
        app.espera_texto("Escreve este código em papel")
        grupos = app.js("return [...document.querySelectorAll('.grupos code')].map(c => c.textContent)")
        verifica(len(grupos) == 14 and all(len(g) == 5 for g in grupos), "o código tem 14 grupos de 5")
        app.carregar("Já o escrevi")
        pedidos = app.js("return [...document.querySelectorAll('label[for^=grupo-]')]"
                         ".map(l => +l.textContent.replace(/\\D/g, ''))")
        app.escrever(f"Grupo {pedidos[0]}", grupos[pedidos[0] - 1])
        app.escrever(f"Grupo {pedidos[1]}", "00000")
        app.carregar("Confirmar")
        app.espera_texto("não confere")
        verifica(True, "um grupo errado não passa")
        app.escrever(f"Grupo {pedidos[1]}", grupos[pedidos[1] - 1].lower())
        app.carregar("Confirmar")
        app.espera_texto("Também num ficheiro cifrado")
        verifica(not any(g in app.texto() for g in grupos), "o código já não está no ecrã")
        app.carregar("Criar família")
        app.espera_texto("Administradores", 30)
        texto = app.texto()
        verifica("este aparelho" in texto, "este aparelho é administrador")
        verifica("Vale mais 90 dias" in texto, "a lista vale 90 dias")
        verifica(os.path.exists(os.path.join(app.dados, "pt.pombo.correio", "administracao")),
                 "a chave de administração ficou gravada (na pasta de ensaio)")
        app.carregar("365 dias")
        app.espera_texto("mudou a validade para 365 dias")
        verifica(True, "mudar a validade aparece no registo")
        verifica("a raiz nomeou" in app.texto(), "o registo mostra a fundação")
        shutil.rmtree(app.dados, ignore_errors=True)

    print("== um familia.json estragado fica à vista")
    dados = tempfile.mkdtemp(prefix="pombo-app.", dir="/var/tmp")
    os.makedirs(os.path.join(dados, "pt.pombo.correio"))
    with open(os.path.join(dados, "pt.pombo.correio", "familia.json"), "w") as f:
        f.write("lixo")
    with App(dados) as app:
        app.espera_texto("Atenção à família")
        verifica(True, "o aviso aparece fora da aba")
        app.carregar("Família")
        disabled = app.js("return [...document.querySelectorAll('button')]"
                          ".find(b => b.textContent.includes('Criar família'))?.disabled")
        verifica(disabled is True, "não deixa criar por cima")
    shutil.rmtree(dados, ignore_errors=True)


if __name__ == "__main__":
    ensaio_familia()
    print("\nTUDO CERTO" if falhas == 0 else f"\n{falhas} verificações falharam")
    sys.exit(1 if falhas else 0)
