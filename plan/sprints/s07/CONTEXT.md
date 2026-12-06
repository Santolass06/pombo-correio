---
description: Pertença e administração (duas camadas, papéis, lista assinada)
status: fechado
---

# S7 — Pertença e administração

O S7 é grande: aqui ficam a visão geral, a transição e as peças; cada bloco de desenho tem o seu ficheiro.

- [A lista assinada: atos, ordem, validade](the-list.md)
- [Raiz em papel e em ficheiro cifrado](root-on-paper.md)
- [Administradores: nomear, retirar, espera de 48 h](admins.md)
- [Painel da família na app](family-panel.md)
- [Inscrição, troca de listas e renovação](enrollment-and-exchange.md)
- [Cancelamento assinado](signed-cancellation.md)
- [Recusas por código e textos num só sítio](rejection-codes.md)
- [Revisão da inscrição](enrollment-review.md)
- [Arrumações](tidying.md)
- [Revisão de `arrumacoes`](tidying-review.md)
- [Correções do core antes dos vetores](core-fixes.md)
- [Revisão do `nucleo`: o que muda](core-review.md)
- [Achados da auditoria: onde ficam](audit-findings.md)
- [Aceitação na receção](reception-acceptance.md)
- O código em inglês (S7b): [../s07b-english-code.md](../s07b-english-code.md)

### S7 — Pertença e administração

Desenho decidido na sessão de detalhe de 2026-12-02. Substitui a proposta
anterior (um só administrador com uma lista que manda em tudo).

**Primeiro ponto.** «Destino confirmado» (em «Auditoria de 2026-12-01»): fecha o
envio para um impostor. Já não é provisório: é metade da camada local abaixo.

#### Duas camadas

1. **Local, sem administrador (o padrão).** Como a partilha rápida dos
   telemóveis: dois aparelhos confiam um no outro quando se aceitam, frente a
   frente ou por telefone, comparando o número de segurança. Quem envia confirma
   o destino («Destino confirmado»); quem recebe pergunta na primeira receção
   «aceitar este aparelho?», com o número à vista. Funciona na rede local, sem
   relay e sem família criada. No terminal, a receção de um desconhecido recusa
   e mostra o número; aceita-se com `--aceitar "<número>"`.
2. **Família, gerida.** Uma lista de membros assinada pelos administradores.
   Quem está na lista é aceite por todos os membros sem aceitação local. É o que
   permite gerir à distância e, com o relay (S8), usá-lo fora de casa.

**A revogação ganha sempre.** Uma revogação assinada por um administrador
sobrepõe-se à aceitação local: um telemóvel roubado e revogado deixa de ser
aceite também por quem o tinha aceitado à mão. As impressões revogadas
guardam-se **para sempre** depois de vistas e nunca expiram com a lista. Só a
**concessão** expira.

#### Papéis

- **Raiz.** Uma chave Ed25519 que **só existe em papel**. Ao criar a família, a
  app gera-a, mostra-a como código para imprimir ou escrever (32 bytes em grupos
  legíveis, com controlo de erros; formato a fixar), confirma que ficou guardada
  pedindo parte dele, e apaga-a do aparelho. Nomeia e retira administradores.
  Usa-se só para recuperar.
  - **Também em ficheiro, mas sempre cifrado** com uma palavra-passe (a app
    sugere uma gerada, 5 a 6 palavras ao acaso, e recusa as fracas); nunca em
    claro. Quem roubar o ficheiro pode tentar adivinhá-la com tempo e sem
    limite, daí a exigência. A app recomenda guardá-lo numa pen fora do
    computador e avisa contra pastas sincronizadas com a nuvem (não o consegue
    impedir). Recuperar: abrir o ficheiro e escrever a palavra-passe, o mesmo
    que escrever o código do papel.
  - Esta palavra-passe não é a «da família» recusada abaixo: só protege o teu
    ficheiro e só tu a sabes. Esquecê-la torna o ficheiro inútil, por isso o
    papel continua recomendado como segunda cópia.
- **Administradores, de 1 a 3.** Cada um assina com uma chave de administração
  própria, gerada no seu aparelho e separada da identidade do aparelho.
  Inscrevem e revogam membros. A app sugere, sem obrigar, um segundo
  administrador.
- **Membros.** Aparelhos inscritos.
- **Convidados** (S9): não são membros.

**Retirar um administrador:**

- Por outro administrador: pedido assinado, com **espera de 48 h** (com teste).
  Todos os administradores são avisados e o visado pode cancelar **em qualquer
  altura**, também depois das 48 h. É uma **saída negociada**: serve para quem
  sai de acordo, ou para quem não está a usar o aparelho. **Contra a vontade do
  visado, só a raiz retira** — também um administrador desonesto ou um aparelho
  de administração roubado (que pode sempre cancelar o pedido).
- Pela raiz: **na hora**, sem espera. É o caminho para um telemóvel roubado ou um
  computador avariado: num aparelho novo, com o código em papel, retira-se o
  administrador perdido e nomeia-se o aparelho novo.
- **O último administrador nunca se retira** (o Tailscale passou a impedir o
  mesmo depois de um cliente ficar com a rede congelada).
- Não há palavra-passe da família: todos os administradores a saberiam (não
  trava nenhum deles) e qualquer coisa derivada dela guardada no relay deixava
  quem o comprometesse adivinhá-la com tempo e tornar-se administrador.

#### Entrar na família

No S7, em pessoa ou por telefone: o aparelho novo mostra um QR ou o número; o
administrador confirma, assina a inscrição e entrega a lista, que o aparelho
passa a seguir (fixa nesse momento a chave da raiz). O convite à distância por
link ou código é do S9.

**Reinstalar a app cria uma identidade nova.** O aparelho volta a ser
convidado, e a app sugere ao administrador revogar a antiga.

#### Transição

Os aparelhos em uso real ficam como estão até ao fim do S7; depois há **uma
única** reinstalação (identidades novas, assinatura nova) e os vetores de
compatibilidade fixam-se nessa altura — depois do S7b (nomes em inglês) e do
S7c (envelope híbrido pós-quântico), que mudam o fio e a identidade.

Na reinstalação sai a compatibilidade que só servia os aparelhos de agora: o
401 sem código para «por aceitar» (o RFC 9110 guarda o 401 para credenciais;
passa a 403 com o código). Um teste-arame
(`o_401_antigo_sai_na_reinstalacao`) falha quando a versão do protocolo mudar.
*Feito no S7b:* a versão passou a 3, o arame disparou e o 401 saiu; quem envia
decide só pelo código.

#### Fica para depois

- **S8:** a lista distribuída e renovada pelo relay; o relay só serve membros.
- **S9:** convite à família por link ou código, e ficheiro por link para quem não
  tem a app.

#### Peças

- [x] Destino confirmado (desenho em «Auditoria de 2026-12-01»; validação entre
      máquinas por fazer).
- [x] Aceitação na receção, na app e no terminal (validação entre máquinas
      por fazer).
- [x] Recusas por código; catálogo de textos.
- [x] Lista: formato, assinaturas, junção, validade por duração, revogações
      permanentes; verificação no `core`/`rede`, também na rede local.
- [x] Cancelamento assinado.
- [x] Raiz em papel: gerar, confirmar, apagar, recuperar; ficheiro cifrado com
      palavra-passe (gerar, exportar, importar). Só no terminal; os ecrãs são
      do painel.
- [x] Administradores: nomear, retirar com espera, cancelar, último protegido.
      Só no terminal; a lista ainda não viaja (ramo da inscrição).
- [x] Painel de administração na app (não no relay: um relay comprometido não
      pode inscrever ninguém) e registo de ações.
- [x] Inscrição por número (o QR vai para o S9); troca de listas depois de
      cada envio; renovação por presença de um administrador.
