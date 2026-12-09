# History: diagnosis, solved and checks

What was found and solved along the way; a record, not a plan. (The names
below are the ones of the time; S7b put the code, the protocol and the files
in English.)

## To do, as soon as possible

- [x] **Do not list one's own device in discovery.** Done: the search gets
  its own fingerprint and drops the advertisement that matches. By
  fingerprint, not by IP (several and changing) nor by name (it repeats across
  distinct devices).

## Diagnosis

A metrics log in `<data>/metricas/eventos.jsonl` (`rede/src/metricas.rs`),
one JSON line per event. It exists because validating between devices is hard:
whoever develops does not see the other devices. The central piece is the
receiver's **time per phase** (network, decryption, verification, disk),
which points at the bottleneck without guessing. See `RUNNING.md`.

It was created precisely for the problem below.

## Solved

- **Speed at 2 MB/s between two Linux machines.** It was the traffic going
  through Tailscale's relay instead of the local network. Each device
  announces by mDNS its LAN IP (`192.168.x`) **and** its Tailscale one
  (`100.x`), and the IP choice sorted by text: `"100..."` comes before
  `"192..."`, so it always chose Tailscale. With both on the same network, the
  traffic went out and back through Tailscale's DERP (~2 MB/s) instead of the
  LAN's ~100 MB/s. The decisive clue was it being **the same in both
  directions**: disk or CPU would be asymmetric, the network is not. Fixed in
  the preference: Tailscale's CGNAT range ranks below any other IPv4, but is
  still used when it is the only path.

## Behaviour notes

- **Cancelling shows on both sides, through a separate channel.** The
  cancellation notice cannot travel over the transfer's connection: that is
  the one being cut, and the notice would die with it (it was the reported
  bug). Each device runs a server, so whoever cancels opens a **new**
  connection to the other (`POST /cancelar/{id}`) to tell it. The sender
  announces its server port in the offer (the reply port), so the receiver
  knows how to notify it; the sending CLI has no server and sends port 0 (it is
  not notified, but Ctrl+C is enough). The 409 stays as a backup in case the
  answer still arrives. Proven by `cancelar_reflete_nos_dois_lados_pelo_canal`,
  with two real servers.
- **A cancellation notice can arrive before the send it cancels**
  (2026-12-06). The receiver can cancel right on accepting, and the notice
  reach the sender before it reads the acceptance and registers the send. The
  registry said «nobody», the notice was lost, and the `PUT`'s 409 did not
  arrive either: the receiver answers without reading the body and closes, and
  whoever is halfway through sending only sees «the connection ended». It
  showed «failed» instead of «cancelled». It only showed with little CPU (the
  Linux CI; here, pinned to one core, it failed 8 in 15). Now the registry
  keeps the notice for 30 s (at most 16) and, when the send registers, counts
  it if the signature is from whoever is on the other side. Test:
  `a_notice_before_the_send_is_registered_still_stops_it`
  (`net/src/registry.rs`); the two-server one passed 25 of 25 on one core.

---

### Check of 2026-11-30

Made on `9a106e2`, the trunk on that date; the later work was discarded.
Everything below was proven on Linux x86-64, **on a single machine**. `core`
**does not build** today for wasm32 (`getrandom` without `wasm_js`); it waits
for S9.

| Sprint | Rechecked | To prove or missing |
|---|---|---|
| S1 | `core` tests | — |
| S2 | `core` tests; identity at `0600` | — |
| S3 | e2e; 400 MB at 329 MB/s in release; `kill -9` of the receiver (5×) and of the sender with identical resumption; two sends at the same time | defects below; ARM64, Windows, LAN and Tailscale were not repeated |
| S4 | mDNS and sending by name on the same machine; does not list itself; warning only the first time | discovery between machines |
| S5 | `svelte-check`; the release app draws the interface and receives 40 MB identical | Windows; sending from the app (needs a gesture); tag `sprint-5` |
| S6 | the pending-share test; the pieces exist in the code | everything on the device |

**Defects confirmed and fixed in Phase A** (loopback), each with a test in
`rede/tests/falhas.rs` or `cli/tests/e2e.rs`, seen failing before and passing
after:

| # | Sprint | Defect | Test |
|---|---|---|---|
| D1 | S3 | a partial file halfway through a chunk → corrupted file, no error | `parcial_com_meio_bloco_a_mais_chega_igual` |
| D2 | S3 | a complete partial not yet renamed → corrupted file | `parcial_completo_por_renomear_chega_igual` |
| D3 | S3 | the same, with a size that is a multiple of the chunk → counted as sent, never published | `parcial_completo_de_tamanho_exato_e_publicado` |
| D4 | S3 | a byte changed in the partial reaches the final file | `byte_alterado_no_parcial_nao_chega_ao_ficheiro` |
| D5 | S3 | the same name replaces the earlier file | `mesmo_nome_com_outro_conteudo_nao_apaga_o_anterior` |
| D6 | S3 | two `PUT`s to the same id corrupt the file | `dois_envios_em_simultaneo_nao_corrompem` |
| D7 | S3 | an empty file is counted as sent and does not arrive | `ficheiro_vazio_chega` |
| D8 | S3 | a destination that does not answer holds the sender (40 s without giving up) | `destino_mudo_nao_prende_quem_envia` |
| D9 | S5 | a cut connection does not emit a failure on the receiver | `ligacao_cortada_a_meio_emite_falhou` |
| D10 | S5 | an invalid chunk does not emit a failure | `bloco_adulterado_emite_falhou` |
| D11 | S5 | a stopped sender leaves the receiver waiting (40 s) | `emissor_parado_liberta_o_recetor` |
| D12 | S3 | the CLI exited with code 0 when the send failed halfway | `disco_cheio_no_destino_sai_com_codigo_de_erro` |
| D13 | S3 | files above about 5 GB were refused (413) | `oferta_de_um_ficheiro_de_20_gib_e_aceite` |
| D14 | S1 | a manifest declaring 4 PiB with a single chunk passed validation (32-bit counter) | `validate_recusa_um_tamanho_que_da_a_volta_ao_contador` |
| D15 | S3 | a name with the null byte made receiving always fail | `qualquer_nome_recebido_da_um_ficheiro_dentro_da_pasta` |

By design, solved in S7: any device on the network sends files without
acceptance, and `/cancelar/{id}` is not authenticated.
