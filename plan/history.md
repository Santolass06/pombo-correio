# Histórico: diagnóstico, resolvidos e verificações

O que se descobriu e resolveu pelo caminho; registo, não plano.

## TODO — ASAP

- [x] **Não listar o próprio dispositivo na descoberta.** Feito: `procurar`
  recebe a impressão digital própria (`impressao_curta`) e descarta o anúncio que
  coincide. Pela impressão, não pelo IP (múltiplo e mutável) nem pelo nome (que
  se repete entre aparelhos distintos).

## Diagnóstico

Registo de métricas em `<dados>/metricas/eventos.jsonl` (`rede/src/metricas.rs`),
uma linha JSON por acontecimento. Existe porque validar entre dispositivos é
difícil: quem desenvolve não vê os outros aparelhos. A peça central é o
**tempo por fase** da receção — `rede_ms`, `decifra_ms`, `verifica_ms`,
`disco_ms` — que aponta o gargalo sem adivinhação. Ver `COMO_CORRER.md`.

Foi criado precisamente para o problema em aberto abaixo.

## Resolvido

- **Velocidade a 2 MB/s entre duas máquinas Linux.** Era o tráfego a passar pelo
  relay do Tailscale em vez da rede local. Cada dispositivo anuncia por mDNS o IP
  da LAN (`192.168.x`) **e** o do Tailscale (`100.x`), e `escolher_ip` ordenava
  por texto — `"100..."` vem antes de `"192..."`, por isso escolhia sempre o
  Tailscale. Estando ambos na mesma rede, o tráfego saía e voltava pelo DERP do
  Tailscale (~2 MB/s) em vez dos ~100 MB/s da LAN. A pista decisiva foi ser
  **igual nos dois sentidos**: disco ou CPU seriam assimétricos, a rede não.
  Corrigido em `preferencia`: a gama CGNAT do Tailscale fica abaixo de qualquer
  outro IPv4, mas continua a ser usada quando é o único caminho.

## Notas de comportamento

- **Cancelar reflete-se nos dois lados, por um canal à parte.** O aviso de
  cancelamento não pode viajar pela ligação da transferência — é essa que está a
  ser cortada, e o aviso morreria com ela (foi o bug relatado). Cada dispositivo
  corre um servidor, por isso quem cancela abre uma ligação **nova** ao outro
  (`POST /cancelar/{id}`) para lho dizer. Quem envia anuncia a sua porta de
  servidor na oferta (`porta_resposta`), para quem recebe o saber avisar; o CLI a
  enviar não tem servidor e manda porta 0 (não é avisado — mas o Ctrl+C basta).
  O 409 fica como reforço para o caso de a resposta ainda chegar. Provado por
  `cancelar_reflete_nos_dois_lados_pelo_canal`, com dois servidores reais.
- **Um aviso de cancelamento pode chegar antes do envio que cancela**
  (2026-12-06). O recetor pode cancelar logo ao aceitar, e o aviso chegar a
  quem envia antes de este ler a aceitação e registar o envio. O registo
  dizia «ninguém», o aviso perdia-se, e o 409 do `PUT` também não chegava:
  o recetor responde sem ler o corpo e fecha, e quem está a meio do envio vê
  só «a ligação terminou». Mostrava «falhou» em vez de «cancelado». Só se via
  com pouca CPU (a CI do Linux; aqui, preso a um núcleo, falhava 8 em 15).
  Agora o registo guarda o aviso por 30 s (no máximo 16) e, quando o envio se
  regista, conta-o se a assinatura for de quem está do outro lado.
  Teste: `a_notice_before_the_send_is_registered_still_stops_it`
  (`net/src/registry.rs`); o de dois servidores passou 25 em 25 num núcleo.

---

### Verificação de 2026-11-30

Feita sobre o `9a106e2`, o tronco nessa data; o trabalho posterior foi descartado.
Tudo o que se segue foi provado em Linux x86-64, **numa só máquina**. O `core`
**não compila** hoje para wasm32 (`getrandom` sem `wasm_js`); fica para o S9.

| Sprint | Reverificado | Por provar ou em falta |
|---|---|---|
| S1 | testes do `core` | — |
| S2 | testes do `core`; identidade a `0600` | — |
| S3 | e2e; 400 MB a 329 MB/s em release; `kill -9` do recetor (5×) e do emissor com retoma idêntica; dois envios em simultâneo | defeitos abaixo; ARM64, Windows, LAN e Tailscale não se repetiram |
| S4 | mDNS e envio por nome na mesma máquina; não se lista a si próprio; aviso só na primeira vez | descoberta entre máquinas |
| S5 | `svelte-check`; app em release desenha a interface e recebe 40 MB idênticos | Windows; envio a partir da app (exige gesto); tag `sprint-5` |
| S6 | o teste `partilha_pendente`; as peças existem no código | tudo o que é no aparelho |

**Defeitos confirmados e corrigidos na Fase A** (loopback), cada um com um teste
em `rede/tests/falhas.rs` ou `cli/tests/e2e.rs`, visto falhar antes e passar
depois:

| # | Sprint | Defeito | Teste |
|---|---|---|---|
| D1 | S3 | parcial a meio de um bloco → ficheiro corrompido, sem erro | `parcial_com_meio_bloco_a_mais_chega_igual` |
| D2 | S3 | parcial completo por renomear → ficheiro corrompido | `parcial_completo_por_renomear_chega_igual` |
| D3 | S3 | o mesmo, com tamanho múltiplo do bloco → dado por enviado, nunca publicado | `parcial_completo_de_tamanho_exato_e_publicado` |
| D4 | S3 | byte alterado no parcial passa para o ficheiro final | `byte_alterado_no_parcial_nao_chega_ao_ficheiro` |
| D5 | S3 | mesmo nome substitui o ficheiro anterior | `mesmo_nome_com_outro_conteudo_nao_apaga_o_anterior` |
| D6 | S3 | dois `PUT` ao mesmo id corrompem o ficheiro | `dois_envios_em_simultaneo_nao_corrompem` |
| D7 | S3 | ficheiro vazio é dado por enviado e não chega | `ficheiro_vazio_chega` |
| D8 | S3 | destino que não responde prende quem envia (40 s sem desistir) | `destino_mudo_nao_prende_quem_envia` |
| D9 | S5 | ligação cortada não emite `Falhou` no recetor | `ligacao_cortada_a_meio_emite_falhou` |
| D10 | S5 | bloco inválido não emite `Falhou` | `bloco_adulterado_emite_falhou` |
| D11 | S5 | emissor parado deixa o recetor à espera (40 s) | `emissor_parado_liberta_o_recetor` |
| D12 | S3 | o CLI saía com código 0 quando o envio falhava a meio | `disco_cheio_no_destino_sai_com_codigo_de_erro` |
| D13 | S3 | ficheiros acima de uns 5 GB eram recusados (413) | `oferta_de_um_ficheiro_de_20_gib_e_aceite` |
| D14 | S1 | um manifesto a declarar 4 PiB com um só bloco passava a validação (contador de 32 bits) | `validate_recusa_um_tamanho_que_da_a_volta_ao_contador` |
| D15 | S3 | um nome com o byte nulo fazia a receção falhar sempre | `qualquer_nome_recebido_da_um_ficheiro_dentro_da_pasta` |

Por desenho, resolve-se no S7: qualquer dispositivo da rede envia ficheiros sem
aceitação, e `/cancelar/{id}` não é autenticado.
