# Ordem dos sprints e dependências

A tabela que decide o que vem a seguir, com os limites por plataforma.

### Sprints seguintes

Numeração nova. Os números S6.1 e S9 a S14 do trabalho descartado, e os do ramo
`s7-relay`, **não** correspondem a estes.

| Sprint | Conteúdo | Ideia anterior | Depende de |
|---|---|---|---|
| S7 | Pertença e administração; recusas por código e textos num só sítio | S9 (confiança), refeita | Fases A–D |
| S7b | Código, protocolo e ficheiros em inglês (os textos da interface ficam) | novo | S7 junto à `main` |
| S7c | Cifra híbrida pós-quântica no envelope (ver «Cifra pós-quântica»); depois, vetores fixos e a reinstalação única | novo | S7b |
| S8 | Relay: funcionar sem Tailscale | S7 | S7c |
| S9 | Navegador: convidados por link/QR e iPhone | S7-R5 e S8 | S8 |
| S9b | Perto de mim: encontrar e emparelhar por Bluetooth (ver «Ideias por implementar») | novo | S7, S9 |
| S10 | Dia-a-dia | S11 | S7 |
| S11 | Clipboard | S10 | S7; relay no S8 |
| S12 | Família: simplicidade e atualizações | S12 | S9 |
| S13 | Apoio à distância | S14 (K1, K2, K6) | S7, S8 |
| S14 | Ecrã partilhado e voz | S13 | S7, S8 |
| S15 | Extras opcionais | S14 (K3, K4, K5) | S8 |
| S16 | Aspeto final: visual e animações; app em português e inglês | novo | todos os anteriores que se façam |

A correção de falhas do antigo S6.1 passou para a Fase A.

#### App em inglês (decidido a 2026-12-01)

Abrange a janela, o terminal e a notificação do Android; o português continua.

- **S7:** as recusas de quem recebe deixam de atravessar a rede como texto, que
  quem envia mostra tal como chega, e passam a **código de erro**, antes de os
  vetores de compatibilidade ficarem fixos (primeira instalação a sério). Os
  textos juntam-se num só sítio, para os ecrãs novos nascerem traduzíveis.
- **S16 (aspeto final):** tradução e escolha entre português e inglês, que por
  omissão segue a língua do aparelho. Fica no fim porque é quando os ecrãs
  existem todos e já não mudam: traduzir antes obrigava a traduzir duas vezes.
  Até lá o catálogo do S7 mantém os ecrãs prontos a traduzir. Decidido a
  2026-12-02.

#### Cifra pós-quântica (decidido a 2026-12-03)

*Porquê.* A 2 de dezembro de 2026, oito empresas (entre elas Apple, Google,
Microsoft, Cloudflare e Anthropic) apoiaram a orientação do governo dos EUA
de migrar «o mais depressa possível» para os algoritmos pós-quânticos do
NIST. O motivo prático é *colher agora, decifrar depois*: quem grava tráfego
hoje pode lê-lo quando houver capacidade para partir a criptografia de curvas.
Fontes: a declaração conjunta, publicada pelos signatários, e a imprensa do
dia. O resultado teórico sobre reticulados (a família do ML-KEM) que veio com
a notícia foi dado como sem ameaça prática; é razão para **híbrido**, não
para esperar.

*O que nos toca.* O envelope embrulha a chave da transferência com uma X25519
efémera de quem envia contra a X25519 **fixa** de quem recebe. Quem gravar uma
transferência (rede de casa, Tailscale, o relay do S8) e um dia partir essa
X25519 lê o ficheiro, e fotos e documentos de família valem décadas. As
assinaturas Ed25519 não se colhem: só servem a quem as falsificar quando
houver capacidade, e mudam-se depois. XChaCha20-Poly1305, BLAKE3 e Argon2id
ficam.

*Desenho (S7c).*
- A chave de cifra da identidade passa a ser **X-Wing** (X25519 + ML-KEM-768,
  draft-connolly-cfrg-xwing-kem), tal como especificado, com o combinador
  dele: não se inventa combinador. Segredo: a semente de 32 bytes do X-Wing,
  no ficheiro `identidade`. Pública: 1216 bytes, no `/identidade` (não cabe no
  anúncio mDNS, que só leva a impressão curta, como hoje).
- `PublicIdentity.encrypting` passa a ser a chave X-Wing; a impressão digital
  (e o número de segurança) cobre-a inteira. Muda o número de todos os
  aparelhos: por isso entra antes da reinstalação única.
- `Envelope` v2: o texto cifrado X-Wing (1120 bytes) em vez da chave efémera;
  a chave que embrulha deriva do segredo X-Wing com BLAKE3 em modo
  `derive_key("pombo-envelope-v2")`, ligada à chave pública de quem recebe, e
  embrulha a chave da transferência com XChaCha20-Poly1305, como hoje.
- Sai o `shared_key` estático-estático da identidade (só os testes o usam; um
  KEM não o tem). O CORE-7 (X25519 de ordem baixa) fica coberto pelas regras
  do X-Wing.
- Dependência nova: a implementação do X-Wing / ML-KEM da RustCrypto, se
  estiver madura nessa altura (confirmar estado e auditoria); senão `ml-kem`
  com o combinador do draft escrito à mão e conferido com os vetores dele.
- `VERSAO` sobe; o limite da oferta (64 MiB) já chega para o kilobyte a mais.

*O que cada lado observa.* Igual a hoje: a oferta leva o envelope; quem
recebe abre-o ou recusa. Uma versão diferente dá `versao_diferente` (426),
que já existe; com a reinstalação única não há mistura em uso.

*Falhas.* Um texto cifrado estragado não rebenta: o ML-KEM tem rejeição
implícita (dá uma chave errada), a abertura falha e quem recebe responde
`nao_e_para_mim`, como num envelope para outro. Uma chave pública com o
tamanho errado recusa-se ao ler a identidade (CORE-5).

*Pré-mortem:* se a ligação morrer a meio da oferta, nada muda: o envelope vai
inteiro na oferta, e a retoma reabre-o como hoje.

*Testes.* Os vetores do draft X-Wing no `core`; ida e volta do envelope;
envelope mexido e para outro aparelho; identidade com chave de tamanho errado;
os vetores de compatibilidade do envelope v2 fixam-se a seguir, no mesmo
sprint.

*Fica para depois.* Assinaturas ML-DSA (identidade e lista da família), antes
de os prazos públicos apertarem; a raiz em papel continua possível, porque o
ML-DSA também nasce de uma semente de 32 bytes. No relay (S8), TLS com troca
de chaves híbrida (X25519MLKEM768).

### Limites por plataforma

Do conhecimento atual das plataformas; **cada um confirma-se com um ensaio** no
sprint respetivo, antes de prometer.

| Capacidade | Android | iPhone/iPad (app web) | Windows, macOS, Linux |
|---|---|---|---|
| Enviar e receber na rede local | sim | não: sem descoberta nem servidor, passa pelo relay | sim |
| Receber com a app fechada | com serviço em segundo plano | não, só um aviso | com a app a correr |
| Tocar para encontrar | por provar | não | não se aplica |
| Comandos remotos | limitados ao que o sistema permite a uma app | não em segundo plano | sim |
| Partilhar o ecrã | com consentimento em cada sessão | **não** | sim; Wayland pede aprovação |
| Ver um ecrã partilhado | sim | sim | sim |
| Clipboard automático | só receber; enviar com um toque | só com toque | sim; GNOME limitado |

Uma app nativa para iOS (conta Apple, 99 €/ano) permite partilhar o ecrã e
trabalhar melhor em rede, mas não elimina todas as restrições em segundo plano.

### Decidido a 2026-11-30 (segunda ronda)

1. **Sem conta Apple.** O mínimo no Android é o 8.
2. **O relay corre num servidor próprio.** Um nó só: o R4 (dois nós) fica em
   aberto. Fica aceite que os convidados veem o IP desse servidor.
3. **Comandos remotos:** detalham-se no S13.
4. **Administração:** resolvida no detalhe do S7 (2026-12-02): raiz em papel, de 1
   a 3 administradores, retirada com espera.

**Antes de cada sprint há uma sessão de detalhe.** As fases A a D
estão aprovadas para avançar já.
