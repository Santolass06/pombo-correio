---
status: closed
---

# Signed cancellation (design, 2026-12-02, branch `cancelamento-assinado`)

Part of [S7](CONTEXT.md). (The names below are the ones of the time.)

*Today.* `POST /cancelar/{id}?sessao=…` for whoever knows the identifier and
the session; both travel in the clear (in the URLs and in the offer's
signature, where the session comes from). Without a session, it applies to
everything with the identifier. Anyone on the network who sees the traffic can
stop someone else's transfer.

*Now.* The notice carries in its body an Ed25519 signature by whoever
cancels, with their identity's key, over `"pombo-cancelar-v1\0" ‖ side ‖ id ‖
0 ‖ session` (side: who cancels, the sender or the receiver). The session
becomes mandatory. Each side already knows who the other is: the receiver has
the sender's identity (it comes in the offer, signed); the sender has the
destination's (it is the one it encrypted for). The cancellable registry keeps
that identity with each transfer and checks the notice against it, and only
against it.

*Happy path.* Whoever cancels stops on their side, signs and notifies; the
other side checks, stops, and shows «cancelled» (as today).

*Failures:*
- a notice without a signature, damaged, or signed by another device (someone
  who saw the identifier and session in the traffic): 403
  `assinatura_invalida` (invalid signature), and nothing stops;
- a notice repeated by whoever caught it: it only counts for that same
  transfer, which already stopped: the session is born from each offer's
  signature and does not repeat;
- a notice for a transfer that already ended, or does not exist: 200 and
  nothing changes (as today);
- a notice from an earlier version, without a signature: refused; the other
  side only sees the connection cut («dropped» instead of «cancelled»). The
  reinstall at the end of S7 ends that mix.

*What each side observes:* whoever cancels, «cancelled» at once; the other,
«cancelled» if the notice arrives and checks, otherwise the connection cut, as
in a network failure.

*Pre-mortem:* if the connection dies halfway through the notice, whoever
cancelled has already stopped; the other concludes «dropped» from the stream
being cut or from the timeout, as today. Signing does not change this: it only
takes the power to cancel away from third parties.

*Left out:* the receiver's notice to a sender that has not yet registered the
transfer (a race already known, before this branch); TLS (S8).

**How it ended.** The protocol's side, cancellation and signing the
cancellation; the cancellable registry keeps the other side of each transfer
(receiver: the offer's identity; sender: the destination event's) and checks
the notice against it. The endpoint answers 403 to a notice that does not check
and 200 when there is nothing left to stop; the session is mandatory. Tests:
the notice only checks for the same device, transfer, session and direction;
the pending offer does not close without a signature, with an intruder's, or
with the opposite direction's; a send does not stop with an intruder's notice;
and the real cancellations, in both directions, still arrive as «cancelled».
Checked on loopback.

**Review of `cancelamento-assinado` (2026-12-03), fixed on the `raiz`
branch.**
- *C1:* the receiver's button on an offer still without chunks only closed the
  card at the timeout (60 s). The pending offer now sees the signal in 100 ms
  slices: the card closes at once and the signed notice goes to the sender
  (before, it only went when the `PUT` arrived). The offer stays marked until
  the timeout; if the notice is lost (the known race: the sender has not yet
  registered the send), the `PUT` that comes gets a 409, which the sender reads
  as «cancelled». It leaves the cancellable registry, so a late notice does not
  give a second «cancelled». *If the connection dies now:* the receiver has
  already shown «cancelled»; the sender sees it through the notice or the 409,
  and if neither arrives, the usual network failure. Test
  `o_botao_numa_oferta_pendente_fecha_logo` (closes at once, 409 afterwards, a
  single event); `cancelar_reflete_nos_dois_lados_pelo_canal` still proves the
  notice.
- *C2:* `PublicIdentity::verify` becomes strict (`verify_strict`). It fixes
  the cancellation notice and the offer's signature, which both go through it.
  Test `so_vale_a_verificacao_estrita` in the identity.
- *C3:* not confirmed. The mutation was run against a filtered test; the
  suite catches it in `enviar_e_receber_o_mesmo_conteudo_cancelam_se_a_parte`,
  which has a send and a reception of the same content with different sessions.
  A comment stays in the test.
- *L8:* a `familia.json` that reads but has entries that do not count gives a
  problem: the rest is followed, without writing over it (it would delete, for
  example, a revocation).
- *L9 and L10:* the name stops deciding who may do what. On signing, it is cut
  at 120 characters; on reading, a longer name is cut for display and the entry
  counts. A long label can be revoked, an old revocation with a long name still
  counts, and an admin appointed with a long name does not leave orphan entries.
  Test `o_nome_corta_se_mas_nunca_decide_quem_pode`.
- *L11:* the window does not show the `familia.json` problem; the comment that
  promised a log was fixed, and the screen stays for the panel.
- *L7* and the rest of *L1* carry on to the enrollment branch.
