---
status: fechado
---

# Aceitação na receção (desenho, 2026-12-02)

Parte do [S7](CONTEXT.md).

#### Aceitação na receção (desenho, 2026-12-02)

- Quem recebe guarda os aparelhos aceites em `aceites.json` (impressão completa e
  nome). O `conhecidos.json` deixa de se usar: registava qualquer um que enviasse,
  sem comparação, e não pode passar a valer como aceitação.
- A decisão faz-se na oferta, depois de conferir a assinatura e abrir o
  manifesto (para mostrar o nome e o tamanho) e **antes** de ler o parcial ou
  reservar o que quer que seja. Não aceite: resposta 403 «por aceitar», e nada
  fica à espera do lado de quem recebe a não ser o pedido na janela.
- Não se segura o pedido HTTP aberto à espera da pessoa: quem envia tem prazos
  de segundos, e uma ligação pendurada em ecrãs de telemóvel morre. Aceite o
  aparelho, quem envia **repete**; na app, com um botão «Tentar de novo» e os
  ficheiros guardados (como no destino por confirmar).
- *O que cada lado observa:* quem envia vê «à espera de que X aceite este
  aparelho», com o seu próprio número, para o outro comparar; quem recebe vê
  «X quer enviar-te «ficheiro» (tamanho). Aceitar este aparelho?», com o número
  de X. Um pedido por aparelho: repetir não empilha cartões.
- *Terminal:* a receção de um desconhecido recusa e mostra o número; aceita-se
  arrancando com `pombo receber --aceitar "<número>"` (pode repetir-se). O
  número só vale para a identidade cujo número é esse, e fica guardado.
- *Pré-mortem:* a ligação cai depois do 403 → nada a limpar, o pedido continua na
  janela; aceitar depois só grava o aparelho. A app fecha antes de aceitar → o
  pedido perde-se e volta com o próximo envio.
- Um vizinho pode encher a janela de pedidos: um cartão por impressão digital, e
  o painel do S10 tratará de silenciar.
- A revogação (lista do S7) entra nesta mesma decisão e ganha à aceitação.
- O campo `novo` da oferta desaparece: toda a oferta que passa é de um aparelho
  aceite.

**Como ficou (2026-12-02, ramo `aceitacao-na-rececao`).**
- A recusa usa o 401, que nenhuma outra recusa usa; o item seguinte («recusas
  por código») troca-o por um código.
- A receção recebe uma função que decide (`receber::Porteiro`), como o envio:
  na app e no terminal é o registo de aceites; os testes de transferência, que
  não são sobre aceitação, passam uma que aceita todos.
- Na janela, quem recebe tem um cartão «Aceitar» / «Agora não» com o número; quem
  envia, um cartão com o próprio número e «Já aceitou — tentar de novo».
- Os guiões arrancam os recetores com `--aceitar` e o número que o emissor
  mostra; o do Android aceita o computador carregando no cartão da app, depois
  de conferir que o número é o dele, e o `android-envia.sh` lê o número da app
  nas Definições.
- De caminho: o teste `dois_envios_em_simultaneo_nao_corrompem` esperava 200 ms
  fixos pela recusa de uma das ligações e falhava com a máquina ocupada; passa a
  esperar pela recusa.
- Provado em loopback: testes de `rede` (desconhecido recusado sem deixar
  parcial, aceite passa, impostor com o mesmo nome recusado, nome mudado), do
  terminal (códigos 4 e aceitação guardada) e da ponte; `scripts/testar.sh`
  completo. Por validar: a janela, os guiões do Android e entre máquinas.
