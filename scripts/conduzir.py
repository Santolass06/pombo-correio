#!/usr/bin/env python3
"""Conduz a app (desktop Linux) por WebDriver: carrega em botões pelo texto,
escreve em campos, lê o que está no ecrã. Prova que a interface carregou e
faz o que diz, e não só que o processo arrancou.

    python3 -I scripts/conduzir.py            # o ensaio da aba Família

Usa o `tauri-driver` (cargo install tauri-driver) e o `WebKitWebDriver` do
sistema; fala o protocolo WebDriver por HTTP, sem mais dependências. Compila
primeiro a app em debug **com a interface embutida** (`tauri build --debug`):
a de `tauri dev` carregava a interface de quem estivesse na porta do Vite, que
podia ser outra árvore.
Cada sessão tem a sua pasta de dados (XDG_DATA_HOME) em /var/tmp: os dados
verdadeiros da app nunca se tocam.

Como módulo, para outros ensaios:

    with App() as app:
        app.carregar("Família")
        app.espera_texto("Ainda não há família")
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

RAIZ = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BINARIO = os.path.join(RAIZ, "target/debug/pombo-correio-app")
DRIVER = shutil.which("tauri-driver") or os.path.expanduser("~/.cargo/bin/tauri-driver")
PORTA_DRIVER = 4444
PORTA_NATIVA = 4445
PORTA_APP = 53318
CLI = os.path.join(RAIZ, "target/release/pombo")


def a_ouvir(porta):
    """Alguém ouve em `localhost` (o Vite pode ouvir só em IPv6)."""
    for familia, tipo, _, _, endereco in socket.getaddrinfo("localhost", porta, type=socket.SOCK_STREAM):
        with socket.socket(familia, tipo) as s:
            if s.connect_ex(endereco) == 0:
                return True
    return False


def livre(porta, segundos=10):
    """Ninguém ouve na porta, depois de dar tempo a quem está a fechar (a app
    ou o driver da sessão anterior)."""
    fim = time.time() + segundos
    while a_ouvir(porta) and time.time() < fim:
        time.sleep(0.2)
    return not a_ouvir(porta)


def esperar(condicao, segundos, o_que):
    fim = time.time() + segundos
    while time.time() < fim:
        valor = condicao()
        if valor:
            return valor
        time.sleep(0.2)
    raise AssertionError(f"ao fim de {segundos} s, nada de {o_que}")


_compilado = False


def compilar():
    """A app debug com a interface desta árvore embutida, uma vez por corrida."""
    global _compilado
    if _compilado:
        return
    r = subprocess.run(["npm", "run", "tauri", "build", "--", "--debug", "--no-bundle"],
                       cwd=os.path.join(RAIZ, "ui"), stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)
    if r.returncode != 0:
        raise SystemExit(f"a compilação da app falhou:\n{r.stderr[-2000:]}")
    _compilado = True


_regra_posta = False


def no_workspace_1():
    """No Hyprland, a janela do ensaio abre em silêncio no workspace 1, para
    não roubar o ecrã a quem está a trabalhar noutro. Só em tempo de execução
    (`hyprctl eval`): some ao recarregar o Hyprland e não mexe na
    configuração. Noutros ambientes não faz nada."""
    global _regra_posta
    if _regra_posta or not os.environ.get("HYPRLAND_INSTANCE_SIGNATURE") or not shutil.which("hyprctl"):
        return
    regra = 'hl.window_rule({ match = { class = "^pombo-correio-app$" }, workspace = "1 silent" })'
    subprocess.run(["hyprctl", "eval", regra], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    _regra_posta = True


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
        compilar()
        no_workspace_1()
        for porta in (PORTA_DRIVER, PORTA_NATIVA):
            if not livre(porta):
                raise SystemExit(f"a porta {porta} está ocupada (outro tauri-driver?)")
        env = dict(os.environ, XDG_DATA_HOME=self.dados)
        # O que o driver e a app escrevem fica na pasta de dados do ensaio,
        # para se ver porque é que uma sessão caiu.
        self.registo = open(os.path.join(self.dados, "driver.log"), "wb")
        self.processos.append(subprocess.Popen(
            [DRIVER, "--port", str(PORTA_DRIVER), "--native-port", str(PORTA_NATIVA)], env=env,
            stdout=self.registo, stderr=subprocess.STDOUT, start_new_session=True))
        # O tauri-driver e o WebKitWebDriver que ele arranca: sem o segundo à
        # escuta, o pedido da sessão cai a meio.
        esperar(lambda: a_ouvir(PORTA_DRIVER) and a_ouvir(PORTA_NATIVA), 20, "o tauri-driver")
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
        # O tauri-driver reaproveita a ligação ao WebKitWebDriver; se este a
        # fechou entretanto, o pedido falha **ao ser enviado** («SendRequest»,
        # no driver.log) e volta como ligação cortada, sem ter chegado à app.
        # Repetir é seguro.
        for tentativa in range(3):
            try:
                with urllib.request.urlopen(pedido, timeout=120) as r:
                    return json.load(r)["value"]
            except urllib.error.HTTPError as e:
                raise AssertionError(f"WebDriver {metodo} {caminho}: {e.read().decode()[:400]}") from None
            except (http.client.RemoteDisconnected, ConnectionResetError):
                if tentativa == 2:
                    raise
                time.sleep(0.2)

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

    def carregar(self, texto, segundos=10):
        """Carrega no botão ativo cujo texto contém `texto`.

        Pelo DOM (`click()`), não pelo clique nativo do WebDriver: esse, de vez
        em quando, derrubava o WebKitWebDriver a meio («connection reset»), e o
        ensaio caía sem nada ter falhado na app. O que se ensaia é a interface,
        não o rato."""
        xpath = f"//button[contains(normalize-space(.), {json.dumps(texto, ensure_ascii=False)}) and not(@disabled)]"
        clicar = """const b = document.evaluate(arguments[0], document, null,
                    XPathResult.FIRST_ORDERED_NODE_TYPE, null).singleNodeValue;
                    if (!b) return false; b.click(); return true;"""
        esperar(lambda: self.js(clicar, xpath), segundos, xpath)

    def escrever(self, rotulo, texto, exato=False):
        """Escreve no campo cujo rótulo contém `rotulo` (ou é, com `exato`:
        «Grupo 1» também está contido em «Grupo 12»).

        Pelo DOM, como o `carregar`: o valor e o evento `input`, que é o que o
        Svelte ouve. A escrita nativa do WebDriver, às vezes, não chegava ao
        campo."""
        r = json.dumps(rotulo, ensure_ascii=False)
        condicao = f"normalize-space(.)={r}" if exato else f"contains(normalize-space(.), {r})"
        xpath = f"//*[@id=//label[{condicao}]/@for]"
        escrever = """const c = document.evaluate(arguments[0], document, null,
                      XPathResult.FIRST_ORDERED_NODE_TYPE, null).singleNodeValue;
                      if (!c) return false;
                      c.value = arguments[1];
                      c.dispatchEvent(new Event('input', { bubbles: true }));
                      return c.value === arguments[1];"""
        esperar(lambda: self.js(escrever, xpath, texto), 10, xpath)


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
        app.escrever(f"Grupo {pedidos[0]}", grupos[pedidos[0] - 1], exato=True)
        app.escrever(f"Grupo {pedidos[1]}", "00000", exato=True)
        app.carregar("Confirmar")
        app.espera_texto("não confere")
        verifica(True, "um grupo errado não passa")
        app.escrever(f"Grupo {pedidos[1]}", grupos[pedidos[1] - 1].lower(), exato=True)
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


def familia_no_cli(dados):
    """Cria uma família com o `pombo` em `dados`, a responder aos grupos que
    ele pede (sem ficheiro da raiz)."""
    p = subprocess.Popen([CLI, "--dados", dados, "familia", "criar"], stdin=subprocess.PIPE,
                         stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    saida = ""

    def espera(padrao):
        nonlocal saida
        fim = time.time() + 30
        while not (m := re.search(padrao, saida)):
            if time.time() > fim:
                raise AssertionError(f"o pombo não chegou a «{padrao}»: {saida[-300:]}")
            if select.select([p.stdout], [], [], 0.2)[0]:
                saida += os.read(p.stdout.fileno(), 4096).decode()
        return m

    pergunta = r"escreve o grupo (\d+) \(vazio desiste\): $"
    grupos = None
    for _ in range(2):
        n = int(espera(pergunta).group(1))
        if grupos is None:
            # Várias colunas por linha: «   1 ABCDE    8 FGHIJ».
            linhas = re.findall(r"^ +\d+ [0-9A-Z]{5}(?: |$).*", saida, re.M)
            grupos = re.findall(r"[0-9A-Z]{5}", " ".join(linhas))[:14]
            assert len(grupos) == 14, f"o pombo mostrou {len(grupos)} grupos"
        saida = ""
        p.stdin.write(f"{grupos[n - 1]}\n".encode())
        p.stdin.flush()
    p.stdin.close()
    assert p.wait(timeout=30) == 0, f"o pombo não criou a família: {saida[-300:]}"


def ensaio_convite():
    """Um `pombo` administrador convida a app, que aceita pelo cartão."""
    print("== entrar na família por convite")
    if not os.path.exists(CLI):
        print(f"  (falta {CLI}: ensaio saltado)")
        return
    if not livre(PORTA_APP):
        # Seria outra app (talvez a verdadeira) a receber o convite.
        print(f"  (a porta {PORTA_APP} está ocupada por outra app: ensaio saltado)")
        return
    admin = tempfile.mkdtemp(prefix="pombo-admin.", dir="/var/tmp")
    try:
        familia_no_cli(admin)
        with App() as app:
            app.carregar("Definições")
            numero_app = esperar(lambda: re.search(r"\d{5}(?: \d{5}){5}", app.texto()), 10, "o número da app").group(0)
            esperar(lambda: a_ouvir(PORTA_APP), 20, "o recetor da app")
            alvo = f"127.0.0.1:{PORTA_APP}"
            r = subprocess.run([CLI, "--dados", admin, "familia", "inscrever", alvo, "--confirmar", numero_app],
                               capture_output=True, text=True, timeout=60)
            verifica("convite foi entregue" in r.stdout, "o pombo inscreveu e convidou a app")
            app.espera_texto("convidou este aparelho para a família")
            numero_admin = subprocess.run([CLI, "--dados", admin, "identidade"], capture_output=True,
                                          text=True).stdout.split(": ")[-1].strip()
            verifica(numero_admin in app.texto(), "o cartão mostra o número de quem convida")
            verifica(re.search(r"Família [0-9a-f]{16}, convite do administrador «", app.texto()) is not None,
                     "o cartão mostra a família e o administrador que assinou")
            verifica(re.search(r"», lista de \d{4}-\d{2}-\d{2}\.", app.texto()) is not None,
                     "o cartão mostra a data da lista")
            app.carregar("É igual — entrar")
            app.espera_texto("Administradores", 20)
            verifica("este aparelho" in app.texto(), "a app entrou e aparece como membro")
            verifica(os.path.exists(os.path.join(app.dados, "pt.pombo.correio", "familia-raiz")),
                     "a app fixou a raiz")
            shutil.rmtree(app.dados, ignore_errors=True)
    finally:
        shutil.rmtree(admin, ignore_errors=True)


if __name__ == "__main__":
    ensaio_familia()
    ensaio_convite()
    print("\nTUDO CERTO" if falhas == 0 else f"\n{falhas} verificações falharam")
    sys.exit(1 if falhas else 0)
