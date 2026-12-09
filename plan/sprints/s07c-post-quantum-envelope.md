---
description: o envelope passa a X-Wing (X25519 + ML-KEM-768), a oferta assina tudo o que leva, e cada aparelho recomeça com uma identidade nova
status: em curso
---

# S7c — Envelope híbrido pós-quântico

O porquê está no [roadmap](../roadmap.md) («Cifra pós-quântica»). Decidido na
sessão de detalhe de 2026-12-06/07, com uma revisão externa da construção e da
integração (fora do repositório) que correu os vetores do draft, tentou partir
o X-Wing e provou cada endurecimento abaixo num protótipo.

## Decisões

| Decisão | Escolha | Consequência |
|---|---|---|
| Construção | X-Wing, draft-connolly-cfrg-xwing-kem-11, sem combinador próprio | protege contra a quebra da X25519 ou da análise clássica do ML-KEM; não contra uma quebra do ML-KEM |
| Biblioteca | `x-wing =0.1.1` (RustCrypto), features `getrandom` e `zeroize`; `ml-kem >= 0.3.4` no lockfile | o README diz «draft 06», mas os três vetores do draft-11 batem; a versão exata não tem auditoria (as de pré-lançamento tiveram) |
| Draft e não RFC | avança-se; atualiza-se quando saírem versões, procura-se alternativa se houver vulnerabilidade | o envelope e a oferta levam versão e identificador do KEM, para mudar sem inventar |
| Identidades e famílias antigas | nenhuma migração: identidade nova, famílias e aparelhos aceites recomeçam | o mais limpo; ainda ninguém usa a app no dia a dia |
| Envelope v1 | recusado, sem caminho de leitura | uma só versão no código |
| Oferta | assinada por inteiro (abaixo) | trava baixas de versão e repetições, no mesmo corte |
| Sigilo futuro | fora do S7c, escrito em [ideas.md](../ideas.md) | quem roubar um dia a semente de um aparelho abre o que gravou antes |
| Nível | ML-KEM-768, o do X-Wing | trocar para 1024 ou outra família é uma versão nova do envelope |
| Assinaturas ML-DSA | sprint próprio (S7d), antes de fixar os vetores e do primeiro uso real | dois cortes seguidos, sem ninguém a usar a app |

## Desenho

**Identidade v4.** O ficheiro guarda 32 bytes de Ed25519 e 32 da semente do
X-Wing (semente nova, nunca a X25519 antiga), com a soma `pombo-identity-v4`.
A `PublicIdentity` leva a chave X-Wing (1216 bytes, em hexadecimal, com o
tamanho conferido ao ler). A impressão digital e o número de segurança cobrem-na
inteira. A chave pública de quem recebe valida-se uma vez, ao ler a identidade:
a metade X25519 tem de ser canónica (menor que p, bit 255 a zero) e não de
ordem baixa. Fica guardada já validada, e o envelope só aceita a chave
validada (um tipo, não uma convenção). Saem `shared_key` e o DH estático.

**Arranque com dados antigos.** Uma identidade v3, uma família, os aparelhos
aceites e as confirmações ficam postos de lado (`*.pre-s7c`), e cria-se uma
identidade v4. A janela e o terminal dizem-no, como no S7b. Ler a v2 e a v3
deixa de existir no código.

**Envelope v2.**
- `seal`: encapsula contra a chave validada; o segredo vem embrulhado num tipo
  que se apaga ao sair de uso e cujo `Debug` não o mostra.
- A chave que embrulha deriva com BLAKE3 `derive_key("pombo-envelope-v2")` de
  segredo ‖ hash da chave de quem recebe ‖ contexto (`file` ou `list`).
- O texto cifrado tem exatamente 1120 bytes, garantido pelo tipo.
- O AAD do XChaCha20-Poly1305 é versão ‖ identificador do KEM ‖ hash da chave de
  quem recebe ‖ contexto.
- `open`: sempre a variante estrita, que recusa a X25519 de ordem baixa. Qualquer
  falha dá o mesmo erro, `not_for_me`, como um envelope para outro aparelho.
- A chave ML-KEM expandida guarda-se com a identidade, para cada abertura não a
  expandir de novo.

**Oferta v2.** A oferta leva às claras o hash da chave de quem recebe (`to`):
uma oferta para outro aparelho dá `not_for_me` sem mais contas. A assinatura
cobre `"pombo-offer-v2\0" ‖ versão ‖ impressão digital de quem envia ‖ versão
do envelope ‖ "XWING-MLKEM768" ‖ hash da chave de quem recebe ‖ contexto ‖
texto cifrado ‖ nonce ‖ chave embrulhada ‖ porta de resposta ‖ manifesto
selado`, com os campos de tamanho variável precedidos do tamanho, e confere-se
antes de abrir o envelope. A raiz Merkle não entra à parte: vai dentro do
manifesto selado, que quem recebe só vê depois de abrir, e o selo já a cobre.
A lista da família (`EncryptedList`) leva uma segunda assinatura,
`envelope_signature`, sobre `"pombo-list-v2\0" ‖ impressão digital ‖ o mesmo
registo do envelope ‖ lista selada`, conferida antes de abrir.

**O que cada lado observa.** Igual a hoje. Um aparelho com a versão anterior
recebe `different_version` (426); a janela diz para atualizar a mais antiga.

**Falhas.**
- Texto cifrado estragado ou para outro aparelho: o ML-KEM devolve uma chave
  errada (rejeição implícita), o AEAD falha, e a resposta é `not_for_me`.
- X25519 de ordem baixa no texto cifrado: recusada pela variante estrita.
  Na chave de um destino: recusada ao ler a identidade, e não se envia.
- Chave ou texto cifrado com o tamanho errado: recusados ao ler o JSON.
- Oferta com versão, KEM, envelope ou porta trocados: a assinatura não confere
  (`invalid_signature`), e o envelope nem se abre.
- Muitas ofertas para gastar CPU: o limite por endereço já trava antes de
  abrir; com a chave expandida guardada, cada abertura custa o mesmo que o
  ML-KEM.

**Pré-mortem:** se a ligação morrer a meio da oferta, nada muda. O envelope vai
inteiro na oferta, e a retoma reabre-o como hoje.

## Peças

- [x] dependências fixadas (`x-wing =0.1.1`, `ml-kem` 0.3.7 no lockfile); teste: os 3 vetores do draft-11 no `core` (`xwing::tests`). O `wasm_js` do `getrandom` fica para o S9, quando o `core` compilar para WASM
- [x] tipos `XWingPublic` (validada), `XWingSecret` (estrita, expandida, apagada), `XWingCiphertext` e `Secret` em `core/src/xwing.rs`; testes: ordem baixa e não canónica recusadas, `Debug` redigido, rejeição implícita
- [x] serde hexadecimal com tamanho conferido para 1216 e 1120 bytes; testes: ida e volta, tamanho errado recusado
- [x] identidade v4 e o arranque que põe de lado os dados antigos (`DataDir::open`); testes: identidade anterior posta de lado com o que dependia dela e aviso, identidade atual estragada trava o arranque sem ser posta de lado; `scripts/drive.py` confirma o aviso na janela
- [x] envelope v2 com o contexto e o AAD; testes: ida e volta, outro destinatário, contexto trocado, cada campo mexido, versão antiga recusada
- [x] oferta v2 e lista assinadas por inteiro; testes: cada campo mexido recusa, oferta para outro aparelho vista antes de abrir, envelope da lista trocado ou forjado recusado
- [ ] o ML-KEM confrontado com outra implementação (encapsular num, abrir no outro)
- [x] `cargo audit` e `cargo deny` no `scripts/test.sh` e na CI (`deny.toml`; `chrono` sem manutenção vem pelo Tauri, aviso aceite)
- [ ] vetores de compatibilidade do envelope v2 e da oferta v2 fixados (gerados já em `net/tests/vectors/v4`; voltam a mudar com o ML-DSA do S7d)
- [ ] `scripts/metrics.py` antes e depois (abrir uma oferta no desktop e no A10)
- [ ] propostas ao `x-wing`: API determinística atrás de `hazmat`, limpeza dos estados de hash, documentar o `getrandom` em WASM, README no draft-11

## Como ficou

{por preencher no fecho}
