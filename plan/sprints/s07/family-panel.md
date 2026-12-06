---
status: fechado
---

# Painel da família na app (desenho, 2026-12-03, ramo `painel`)

Parte do [S7](CONTEXT.md).

#### Painel da família na app (desenho, 2026-12-03, ramo `painel`)

Uma aba nova, **Família**. A lógica fica na `rede` (como o resto: a app e o
terminal só diferem no que mostram): `familia::Painel` é o retrato para
mostrar — validade, administradores, pedidos e quanto falta, membros,
revogados, registo de ações, se este aparelho administra e o problema do
`familia.json` — e as ações (nomear este aparelho, pedir ou fazer a retirada,
cancelar, revogar, mudar a validade) passam a funções da `rede` que o terminal
também usa. O `pombo familia estado` passa a mostrar o `Painel`; `pombo
familia registo` mostra o registo; `revogar` e `validade` entram no terminal.

*Ecrãs:*
- **Sem família:** o que é, e «Criar família». Criar mostra o código (14
  grupos numerados) e o aviso; «Já o escrevi» pede dois grupos ao acaso;
  depois, opcional, «Guardar também num ficheiro cifrado» (palavra-passe
  sugerida ou escolhida, escrita duas vezes). A fundação vive no Rust entre os
  passos; desistir larga-a e não fica nada.
- **Problema no `familia.json`:** aviso no topo da app e na aba (o L11).
- **Com família:** validade; administradores (este aparelho marcado); pedidos
  com as horas que faltam; membros; revogados; registo. Quem administra vê os
  botões: pedir a retirada, revogar (em dois toques: é para sempre), validade,
  cancelar um pedido contra si. Com a raiz (código escrito, ou ficheiro e
  palavra-passe): nomear este aparelho, retirar já, cancelar um pedido.

*A raiz e os ficheiros na app.* O código e a palavra-passe passam pela ponte
(são texto pequeno; os bytes de ficheiros continuam a não passar). O Rust
abre os seletores — o diálogo do sistema no desktop, o seletor do Android no
Android — e lê ou grava ele próprio: ler o ficheiro da raiz guarda-o no Rust
até à palavra-passe chegar; gravar escolhe o sítio **antes** de criar a
família, cria, e só então escreve (no Android, se criar falhar, apaga o
documento vazio que o seletor criou).

*O que cada lado observa:* só este aparelho. Os outros sabem das mudanças
quando a lista lhes chegar (ramo da inscrição); o painel di-lo.

*Falhas:*
- desistir a meio da criação, ou fechar a app: a fundação perde-se, nada
  gravado (como no terminal);
- o seletor de gravar cancelado: pergunta-se antes de criar, por isso nada
  muda; o ficheiro escolhido já existe (desktop): recusa-se, nada muda;
- a escrita do ficheiro falha depois de criar: a família existe, diz-se que o
  papel vale e que o ficheiro não ficou;
- a raiz é de outra família, ou a palavra-passe está errada: diz-se, nada muda;
- uma ação que não faria nada: a mensagem do `porque_nao`, nada muda.

*Fica de fora:* inscrever aparelhos e fazer a lista chegar aos outros (ramo da
inscrição); exportar a raiz de papel para ficheiro na app (o terminal faz).

**Como ficou (2026-12-03, ramo `painel`).**
- `rede::painel`: `Painel` e as ações (`nomear_este`, `retirar`,
  `cancelar_pedidos`, `revogar`, `mudar_validade`, a raiz do papel ou do
  ficheiro, a leitura com limite do ficheiro). O terminal passou a usá-las;
  `pombo familia revogar`, `validade` e `registo` são novos.
- O `porque_nao` recusa também a validade fora das opções ou igual à atual, e
  revogar ou inscrever um aparelho já revogado.
- A app: aba Família (`ui/src/lib/Familia.svelte`) e `ui/src-tauri/src/familia.rs`;
  o problema do `familia.json` fica à vista em todas as abas. Revogar pede dois
  toques. Sair da aba larga a família a nascer e o ficheiro da raiz escolhido.
- `scripts/conduzir.py` conduz a app por WebDriver (`tauri-driver` com o
  `WebKitWebDriver`), numa pasta de dados de ensaio: carrega em botões pelo
  texto, escreve, lê o ecrã. Corre no `testar.sh` quando há ecrã. Ensaia criar
  (grupo errado recusado, o código sai do ecrã), a validade, o registo e o
  aviso de um `familia.json` estragado.
- *Onde está provado:* desktop Linux, numa só máquina, build debug. O seletor
  de gravar e de abrir (diálogo nativo e o do Android) não se conduz por
  WebDriver: o caminho com ficheiro cifrado na app só está compilado (também
  para Android), não ensaiado. Fica para os aparelhos.
- *De passagem, uma corrida no cancelamento de uma oferta ainda sem blocos:*
  com o botão carregado e o ciclo da oferta por o ver (fatias de 100 ms), o
  `PUT` dos blocos que chegasse nesse intervalo levava o 409 com quem envia a
  mandar o corpo; a ligação caía-lhe antes de o ler, e concluía «falhou». O
  `blocos` passa a anunciar (e a entregar o aviso assinado) antes de
  responder. O teste `cancelar_reflete_nos_dois_lados_pelo_canal` falhava
  cerca de 1 vez em 10–15; depois, 80 em 80 (loopback).

**Revisão de `painel` (2026-12-03), corrigida no ramo `inscricao`.** Sem
quebra criptográfica. Decidido com o dono: as 48 h são uma saída negociada (o
texto mudou, o protocolo não) e as revogações de um retirado limitam-se ao
`alcance` (ver «Administradores»; o `alcance` saiu na revisão seguinte).
Corrigido:
- *P1 (maior):* app e terminal no mesmo `familia.json` já não perdem atos um do
  outro. Ao ler, a `Familia` vê se o ficheiro mudou (tamanho, data, inode) e
  junta-o ao que tem; se a memória tinha atos que o disco não, regrava-o. A
  escrita faz-se com uma tranca (`familia.trava`) e junta primeiro o disco, se
  mudou. Teste com duas instâncias no mesmo ficheiro.
- *P2:* o `quando` mostrado limita-se a 31-12-9999 e a data na interface dá
  «?» se não se formatar (um `u64::MAX` assinado partia a aba).
- *P3:* o painel deixou de ser quadrático (revogados por conjunto, pedidos
  calculados uma vez) e leva só as 200 linhas mais recentes do registo, com o
  total; a vista lê-se fora da thread da janela. 10 000 revogações: abaixo de
  3 s em debug (teste).
- *P4:* «expirada» à vista na app e no terminal, com o que a faz voltar.
- *P5:* «Reparar» também na app, no cartão do problema.
- *P6:* no Android, o ficheiro da raiz relê-se depois de escrito; se falhar ou
  não conferir, apaga-se. *Compilado (clippy para arm64), não provado em
  aparelho.*
- *P7:* um pedido cujo autor ou visado saiu, ou que deixaria o último, diz «já
  não se aplica» e não conta horas.
- *P8:* «Nunca» mostra o aviso, na app e no terminal.
- *P9:* a reserva vê-se, e a raiz retira-a antes de entrar.
- *P10–P12:* revogar avisa que não retira a chave de administração e nomeia o
  aparelho; o segundo toque desarma com outra ação ou ao fim de 8 s; o
  terminal escolhe por chave sem duplicados; plurais.
- *P13:* o `conduzir.py` compila a app com a interface embutida, em vez de
  carregar a de quem estiver na porta do Vite.
- *P14:* `quick-xml` atualizado (`cargo update -p plist`).
- *P16, P17:* testes da chave que não grava depois da lista e do cancelamento
  pela raiz.
