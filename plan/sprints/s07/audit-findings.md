---
status: fechado
---

# Achados da auditoria: onde ficam (revisto a 2026-12-02)

Parte do [S7](CONTEXT.md).

#### Achados da auditoria: onde ficam (revisto a 2026-12-02)

Conferidos contra o código da `main` (`a1247f0`). Os pormenores ficam no
relatório, fora do repositório.

- **Já resolvidos pela Fase A:** UI-TAURI-1 (cada cartão tem chave própria);
  exploits-1 e 5 (cancelar exige a sessão da transferência e, desde o ramo
  `cancelamento-assinado`, a assinatura do outro lado).
- **Resolvem-se com o desenho do S7:** exploits-3 (aceitação na receção);
  receber-3 e 4 (a oferta pendente à espera da decisão tem de fechar bem, por
  código); descoberta-9, UI-TAURI-12 e 15 (o «já vi este aparelho» passa a ser
  a confiança local, registada só depois de aceite); enviar-3 (validar o
  `Aceite`: a raiz, o número de blocos e a sessão já se conferem; falta o
  recibo assinado que distinga «já tenho tudo» de uma mentira); enviar-11 (o e2e do terminal cobre as recusas por código);
  android-10 (texto claro e cancelamento: o cancelamento assinado no S7, o TLS
  no S8).
- **Antes de os vetores ficarem fixos (fim do S7):** CORE-5 (validar a
  identidade ao ler), CORE-7 (recusar chaves X25519 de ordem baixa), CORE-11
  (`verify_strict`), CORE-9 (limites do manifesto no `core`), CORE-12 (vetores
  com mais de um bloco), CORE-10 (apagar
  segredos da memória; pesa mais agora, com a chave da raiz e as de
  administração).
- **Gravação em disco, junto com a nova confiança local:** descoberta-7 e 8
  **feitos** a 2026-12-02 (o `conhecidos.json` deu lugar a `destinos.json` e
  `aceites.json`, gravados como a identidade: de uma só vez, `0600`, sem seguir
  ligações simbólicas, lidos com limite de 1 MiB); receber-7 e 8 feitos nas
  «Arrumações» (publicação por ligação dura, e uma ligação quebrada no nome
  passa ao nome seguinte).
- **Arrumações pequenas, num ramo à parte no S7:** descoberta-3 e infra-docs-6
  (a `rede/` ainda escreve no terminal); descoberta-16 (limitar o comprimento do
  nome); enviar-8, descoberta-13 e infra-docs-5 (uma só constante de porta);
  enviar-7 (barra do terminal); android-4 (tirar o FileProvider, que não se usa);
  descoberta-11 (métricas `0600`); descoberta-14 (nome e pasta no macOS:
  conferir se o enviar-9 já o cobriu).
- **No fim do S7, com a integração contínua:** infra-docs-2 (formato,
  `shellcheck`, auditoria de dependências), 3 (ações fixas por commit), 4 (versão
  mínima do Rust), 16 (soma de verificação do Gradle); android-9 (lint por nível
  de API).
- **S10 (dia-a-dia):** UI-TAURI-6, 7, 8, 9, 10, 13, 14, 16, 17; enviar-2 (sobe de
  gravidade quando houver fila e vários destinos), 5, 10; receber-9 e 10;
  descoberta-10; android-6 (pedir notificações).
- **S16:** UI-TAURI-11 (acessibilidade e língua).
- **Dívida de validação:** android-8 (a ensaiar em Android anterior ao 16).
- **Aceites:** android-7 (decisão do S6); CORE-13 (sem gerador aleatório, parar
  é o certo); descoberta-5, 6 (IPv6 de ligação local e nome repetido, raros em
  casa; revêem-se se aparecerem); infra-docs-7, 8, 10, 11, 15 (scripts de
  ensaio: corrigem-se quando se lhes mexer). Já feitos: infra-docs-12, 13; o 14
  e o 9 conferem-se ao tocar no PLANO e no Android.
- **Alerta do glib** (Dependabot): só no Linux, via GTK 3 do Tauri, sem
  correção enquanto o Tauri não passar ao GTK 4; o nosso código não usa a
  parte afetada. Fica aberto e revê-se em cada sprint.
