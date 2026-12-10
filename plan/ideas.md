# Ideas not yet implemented

Proposals still without a sprint, or waiting for one.

These are not sprints. They are directions discussed and judged feasible,
kept so they are not lost, with the traps already marked, so the idea does not
come back prettier than it is.

### Near me: find and pair over Bluetooth (proposed on 2026-12-02)

Like phones' quick sharing (Quick Share, AirDrop): see who is near, even
without a network in common, and send with a tap. Bluetooth only **finds and
pairs**; the bytes go through the paths that already exist: the local network
if there is one, otherwise the relay, as a **single-use link** (S9's) handed
over Bluetooth instead of by message. That way the switch to Wi-Fi Direct,
where Quick Share's flaws showed up (CVE-2024-38271), is not inherited.

What is taken from Quick Share and Samsung Quick Share:

- **Visibility in levels:** the family's devices always see each other; for
  the others, «visible to everyone for 10 minutes», which goes back on its own.
- **Between one's own devices nobody is asked:** in the family, files are
  received without a question (already so in S7).
- **A QR for whoever cannot use Bluetooth:** Quick Share sends to an iPhone
  by QR with the file encrypted in the cloud for up to 24 h. Here, S9's QR
  through the relay.
- **A link with a deadline and limits** (Samsung's lasts 2 days): already in
  S9.
- Not taken: the link to AirDrop (Apple's closed protocol) or Samsung's
  «private sharing», which Samsung itself is withdrawing.

Per platform (to confirm with a run, like everything in «Limits per
platform»):

| | Advertise | Scan |
|---|---|---|
| Android | yes (Android 12+ Bluetooth permissions) | yes |
| Linux | yes, BlueZ (crate `bluer`) | yes |
| macOS | yes in the foreground; in the background the advertisement is only readable by Apple devices | yes |
| Windows | an advertising API exists; custom data to be confirmed | yes |
| iPhone (web app) | **no**: Safari has no Web Bluetooth | **no**: uses the QR |

Risks: Bluetooth advertisements let a device be followed up close (hence
identifiers that change, and only in visible mode); pairing at a room's
distance does not prove who it is (the number is shown, as in S7). It depends
on S9 (the single-use link) and on S7's local layer. It comes **right after
S9**, as S9b (decided on 2026-12-02): it reuses almost all of the link.

### Forward secrecy for transfers (proposed on 2026-12-07, decided on 2026-12-10)

With S7c's envelope, whoever one day steals a device's X-Wing seed opens the
transfers they recorded before. An encryption key that rotates (daily, for
example), signed by the identity and published at `/identity`, limits that to
its period; deleting the old ones closes the window.

Decided: it is the first piece of S8, before the relay carries anything. It
does not ride on S7d's single reinstall because it adds and changes nothing
frozen: the rotating keys live in their own file beside the identity, signed
by it, and the envelope names the key it was sealed to. Until the relay, a
recording needs someone already inside the home network who later also takes
a device's seed; the relay is what makes recording cheap, so it waits for
this.

### The relay as a capability, not a device

Today the relay is fixed servers. The right generalization: **any stable,
reachable node advertises the relay capability**, and the network picks
whoever is up. The always-on servers are just the ones most likely to qualify.
It fits the active-active design S8 already has: it is the right way to design
it, not a separate feature.

- **Rank by suitability**, do not accept any volunteer: uptime, reachability,
  and *not being on battery*.
- **Phone-as-relay is allowed as a last resort, but the UX is not designed
  around it.** It fails exactly in the scenario that motivates it: "no power at
  home, I host on the Android" is the phone on battery, on mobile data behind
  CGNAT, with the OS killing background processes. On iOS a server cannot even
  run. It is the worst possible node precisely when you would reach for it.

### Remotely telling a trusted device to start hosting

It rides on the authenticated notification channel S8 needs to have, so it is
not free but it is on the way. **Not negotiable: the command must be signed by
a trusted device.** Opening services on a remote order is a tempting attack
surface; the Ed25519 signature we already have solves it. It is S13.

### Remote support: seeing the screen + voice

A concrete, valuable use case: **seeing another person's screen and talking
to them to help**. It is a second product, but it reuses the identity, pairing
and discovery base (`core/` and part of `net/`): only the transport layer
changes.

- **It needs WebRTC** (the same we postponed for NAT hole punching: it gets
  two reasons to exist) and native screen-capture plugins on Android.
- **Voice is almost free** once there is video: it is one more track on the
  same connection. The instinct to add voice chat is right.
- **Several watching works for small numbers.** One sender to N participants
  is N direct connections; for a few it is enough. Only dozens of viewers would
  need a server redistributing, which a modest machine would not handle, but
  that is not the case.
- **The wall is the iPhone.** A PWA on iOS **does not capture its own
  screen**: Safari lets you *see* a shared screen, not *share* its own. Helping
  with someone's Windows or Android: easy. Helping with their *iPhone*: needs a
  native iOS app (99 €/year). It is the device where help is most needed and
  the only one the PWA does not reach, and that, not file sharing, is what
  would justify the Apple account.

### Remote control: a separate decision, marked on purpose

"Helping someone" tends to turn into *"clicking for them"*, and that is
**remote control**, not screen sharing. A huge jump in complexity and security
surface, and forbidden at the root on iOS. Seeing + voice solves ~70% of the
cases ("press the blue button at the top"); controlling solves the rest but is
another monster. It stays marked apart so it does not come in disguised as
screen sharing.
