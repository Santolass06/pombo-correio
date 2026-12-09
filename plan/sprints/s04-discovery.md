---
status: closed
---

# S4: discovery and known devices ✅

No more addresses typed by hand on the local network. (The names below are
the ones of the time.)

`cli/src/descoberta.rs` · `cli/src/conhecidos.rs`

**Done**
- [x] mDNS: announce when receiving, discover when sending.
- [x] `pombo dispositivos` lists who is waiting.
- [x] `pombo enviar <file> "Device name"`, without an address.
- [x] A registry of known devices, with a warning the first time.
- [ ] QR: postponed to S5, where there is a screen to show it.

**Decisions**

- **The literal address still works and does not even touch mDNS.** It is
  the path of Tailscale and of everything outside the local network: mDNS is
  multicast and does not cross routers. The network is only searched when what
  the user typed does not look like an address, which also avoids waiting
  three seconds for nothing.
- **The safety number only shows the first time.** Showing it for every file
  from an already known device would teach people to ignore it, which is the
  worst thing to do to a check. If the name changes, the earlier one is shown;
  if the identity is another, it is a new device again.
- **The registry is keyed by fingerprint, never by name.** The name is
  chosen by the owner and changes whenever they like; the fingerprint derives
  from the keys and only changes if the device really is another, which is the
  case to detect. Test: `a_identidade_manda_e_nao_o_nome`.
- **Failing to announce does not stop receiving.** On a network that blocks
  multicast, typing the address still works; aborting would trade a lost
  convenience for a total failure.
- **The fingerprint announced in the TXT is not for authentication**: anyone
  can announce whatever they want. It distinguishes two devices with the same
  name. What authenticates is the envelope, which only the key's owner opens.

**Difficulties and details**

- **The set of addresses has no order.** A machine with Wi-Fi, cable and
  Tailscale announces several, and the library hands them over in a `HashSet`.
  Taking the first gave different addresses on each run: on the first run a
  global IPv6 came out, on the next another could. Now IPv4 is picked first,
  with a textual tie-break: on a home network IPv4 always works, while IPv6
  depends on the router and the firewall. `loopback` is dropped, because a
  device announcing `127.0.0.1` is talking about itself.
  Test: `a_escolha_nao_depende_da_ordem_de_entrada`.
- **The mDNS host name must be unique on the network**, and the readable
  name does not do because it can repeat. `pombo-<16 fingerprint digits>.local.`
  is used, which besides being unique has no characters to escape.
- **The announcement is withdrawn on exit** (`Drop`). Without it, a device
  that was turned off would keep showing in the others' list for minutes, and
  whoever sent to it failed without understanding why.
- **A corrupted known-devices file does not stop receiving.** The memory of
  who already came by is lost, which is a nuisance and not a failure.
