# Mapa de funcionalidades

O que a app faz, visto por quem a usa: como se chega a cada coisa e o que prova
que funciona. É o vocabulário comum de um pedido («o cartão do convite») e o
ponto de partida para o ensaiar: `python3 -I scripts/app.py start`, depois
`press`, `snapshot` e `screenshot` ([COMO_CORRER.md](../COMO_CORRER.md)).

Cada prova nomeada existe no ficheiro indicado; `scripts/guards.py` confere-o.

## Dispositivos

| Funcionalidade | Como se chega | Trava-a |
|---|---|---|
| a app abre com a interface carregada | abrir a app | `scripts/drive.py` (espera pelos separadores) |
| ver os aparelhos da rede | separador Dispositivos | `lan_beats_tailscale` em `net/src/discovery.rs` |
| enviar um ficheiro, byte a byte | Dispositivos → um aparelho → escolher o ficheiro | `file_crosses_the_network_byte_for_byte` em `cli/tests/e2e.rs` |
| a lista já traz o endereço (não volta a procurar) | Dispositivos → um aparelho | `right_hint_skips_the_search` em `net/tests/address_hint.rs` |
| comparar o número de segurança da primeira vez | o primeiro envio a um destino | `unknown_destination_receives_nothing_until_confirmed` em `net/tests/confirmed_destination.rs` |
| aceitar um aparelho que quer enviar | o cartão «quer enviar» do lado de quem recebe | `unknown_is_rejected_until_accepted` em `net/tests/acceptance.rs` |
| partilhar de outra app (Android) | Ficheiros → Partilhar → Pombo-Correio | `scripts/android-send.sh` |

## Transferências

| Funcionalidade | Como se chega | Trava-a |
|---|---|---|
| retomar onde ficou | enviar de novo o mesmo ficheiro | `resume_from_aligned_partial_arrives_identical` em `net/tests/failures.rs` |
| o mesmo ficheiro não se duplica | enviar duas vezes | `resending_the_same_file_does_not_duplicate_it` em `cli/tests/e2e.rs` |
| cancelar, de qualquer dos lados | separador Transferências → Cancelar | `cancel_reaches_both_sides_through_the_channel` em `net/tests/cancel.rs` |
| o progresso chega ao fim do ficheiro | separador Transferências | `the_last_progress_covers_the_whole_file` em `net/tests/failures.rs` |
| um cartão acabado não volta atrás ([os estados](statechart.md)) | separador Transferências | `ui/tests/statechart.test.ts` |
| disco cheio no destino diz-se | enviar para um destino sem espaço | `full_disk_at_destination_exits_with_error_code` em `cli/tests/e2e.rs` |

## Família

| Funcionalidade | Como se chega | Trava-a |
|---|---|---|
| criar a família, com a raiz em papel ou ficheiro | Família → Criar família | `family_run` em `scripts/drive.py` |
| inscrever um aparelho (o convite) | Família → Inscrever um aparelho; do outro lado, o cartão do convite | `invitation_run` em `scripts/drive.py` |
| um membro envia sem comparar números | enviar entre dois membros | `a_member_passes_without_question_or_comparison` em `net/tests/family.rs` |
| revogar um aparelho | Família → Revogar | `a_revoked_device_does_not_deliver_even_if_accepted_by_hand` em `net/tests/family.rs` |
| a troca periódica da lista | sozinha, entre membros à vista | `invite_accept_and_exchange_lists` em `net/tests/invitation.rs` |
| o aviso «nenhum membro reconhece este aparelho», e sair | Família, quando a cópia é de um administrador retirado | `a_removed_admins_old_copy_warns_and_lets_leave` em `net/tests/invitation.rs` |
| só uma recusa assinada conta para esse aviso | (por baixo do aviso) | `only_a_signed_refusal_marks_the_family_unknown` em `net/tests/family_rules.rs` |
| um administrador retirado sai | Família → Sair | `a_removed_admin_key_can_leave` em `net/tests/family_rules.rs` |
| uma identidade de uma versão anterior é posta de lado, com o que dependia dela, e dito | abrir a app depois de atualizar | `migration_run` em `scripts/drive.py` |
| uma identidade que não se lê é explicada na janela, sem a tocar | abrir a app com a identidade estragada | `broken_identity_run` em `scripts/drive.py` |

## Definições

| Funcionalidade | Como se chega | Trava-a |
|---|---|---|
| o número de segurança deste aparelho | separador Definições | `invitation_run` em `scripts/drive.py` |
