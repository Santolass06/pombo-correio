# Pitfalls already paid for (do not repeat)

Each one cost a session. A new pitfall first becomes a check (a test, a guard
in `scripts/guards.py`, a step of a run). It only stays here in prose if it
needs judgment no check gives ([rules.md](rules.md)).

## Locked by a check

Whoever repeats one of these sees `scripts/test.sh`, the CI or the run fail.

| Pitfall | Locked by |
|---|---|
| An admin the root removes stays, by having asked the others out with an old order, or by filling the list (S7e-01) | `an_admin_who_asked_the_others_out_with_an_old_order_does_not_survive_the_root` and `a_full_list_still_takes_the_roots_removal_and_passes_it_on_to_another_full_one` in `core/src/family.rs` |
| The old key of a reinstalled device still accepted (S7e-08) | `the_same_device_reinstalled_takes_the_place_of_its_old_key_everywhere_even_where_it_was_open` in `net/src/destinations.rs` |
| A merge that passes the 3000 acts saves a list no device can read again (S7e-02) | `a_merge_past_the_limit_is_refused_and_one_that_compacts_to_it_is_not` in `core/src/family.rs` |
| A family list that cannot be read turned a revoked device back into one accepted by hand (S7e-03) | `with_a_family_list_that_cannot_be_read_nobody_passes_not_even_a_device_accepted_before` in `net/src/trusted.rs` |
| A walk on the keyboard counted as a strong password for the root (S7e-04) | `rejects_obvious_weak_ones` in `core/src/root.rs` |
| A file already here not found past a deleted number, and received again (S7e-07) | `the_same_content_is_found_past_a_gap_in_the_numbers` in `net/src/receive.rs` |
| What the app learned as it opened, told before the screen was listening, and lost (S8: a kept file already collected) | `relay_run` in `scripts/drive.py`: the app looks only after the screen says it is ready |
| An invitation that arrived while the app was still loading, kept but never shown (seen on a slow Android start) | `what_arrived_before_the_screen_was_listening_is_still_pending` in `ui/src-tauri/src/lib.rs` |
| An answer cut by the network read as a forgery («did not prove its key») | `a_deposit_cut_anywhere_still_arrives_whole` in `relay/tests/collecting.rs` |
| A lost «deposited» answer leaving an orphan deposit at the relay for 7 days | `a_deposit_cut_anywhere_still_arrives_whole` in `relay/tests/collecting.rs` |
| A collection cut by a blip waiting a whole minute before it is tried again | `a_failed_collection_is_tried_again_soon_then_less_often_up_to_a_minute` in `net/src/receive.rs`, `a_collection_cut_anywhere_resumes_and_arrives_whole` in `relay/tests/collecting.rs` |
| An upload whose connection went silent holding the deposit, so the resume is refused as busy | `a_new_upload_takes_over_from_one_that_went_silent` in `relay/tests/relay.rs` |
| checking the app means proving the interface loaded, not only that the process did not crash | `scripts/drive.py` (waits for the tabs) |
| file bytes never cross the Tauri IPC (it serializes to JSON and collapses) | `scripts/guards.py`, `bytes_over_ipc` |
| a refusal answered while the file is still arriving, and the connection closed with bytes unread: Windows throws the answer away and the sender sees a dropped connection instead of why (S7e) | `net/tests/failures.rs`, `a_refused_sender_can_still_read_why_while_its_file_is_on_the_way` |
| a key kept inline (35 KB for an expanded ML-DSA key) overflows the 1 MB main stack of Windows, unseen on Linux with its 8 MB (S7e) | `cli/tests/e2e.rs`, `every_command_runs_in_half_the_stack_windows_gives_the_main_thread`; `core/src/identity.rs`, `an_identity_moves_without_copying_its_keys_across_the_stack`; `Cargo.toml`, `large_stack_frames` and `large_futures` |
| one message has many valid hybrid signatures (hedged ML-DSA): nothing is named by signature bytes | `scripts/guards.py`, `signature_as_identifier` |
| a hash crate that sees keys leaves them in its state, because the `zeroize` of the crate above does not reach it (x-wing to `sha3`; `shake` was wiped only because ml-dsa asked for it) | `core/src/xwing.rs`, `the_hashers_that_see_keys_wipe_their_state_on_drop` |
| encapsulating with randomness the caller chose, which x-wing lets anyone call | `clippy.toml`, `disallowed-methods` |
| a raw Ed25519 or ML-DSA key outside `hybrid` signs without the other half or without its Domain | `clippy.toml`, `disallowed-types` |
| an answer the sender acts on (`Acceptance`, its `have`) must be signed by the destination over the offer's nonce, or a LAN host makes it say «sent» | `an_acceptance_that_does_not_match_the_offer_or_its_signer_is_rejected` in `net/src/send.rs` |
| a signed offer can be posted again by anyone who saw it; the receiver takes each nonce once | `the_same_signed_offer_is_taken_once` in `net/tests/same_content.rs` |
| an older identity format is recognised by its own layout and checksum, never by «not the current magic» | `a_current_identity_damaged_in_its_header_is_damaged_never_older` in `core/src/identity.rs` |
| an old file name left beside a current identity must not set the current one aside | `an_old_name_left_beside_the_current_identity_never_costs_the_current_one` in `net/src/data_dir.rs` |
| a device on the LAN can answer with an endless body; every answer is read under a limit | `clippy.toml` (`reqwest::Response::json`), `an_endless_answer_is_cut_at_the_limit` in `net/tests/compatibility.rs` |
| a route that keeps its name across versions answers the old client with a body it cannot parse; `/identity` carries the version so both sides see a 404 | `another_version_404_says_so` in `net/tests/compatibility.rs` |
| the same family act signed twice has one id and two signatures: the merge keeps the smaller one, or the order of merging decides | `the_same_act_signed_twice_keeps_the_smaller_signature_whichever_side_merges` in `core/src/family.rs` |
| a merge that is commutative on the tests sampled can still depend on order for some list; the family merge is proved for every list | `the_merge_agrees_with_the_lean_model` in `core/src/family.rs` |
| a commit message written in Portuguese after the rule that everything is in English (the S7c history up to `07a205a` is history) | `portuguese_commit` in `scripts/guards.py` |
| a test script on a fixed port: another `pombo` on the network answers in its place and a check passes falsely (AUD-P18) | `scripts/processes.sh`, a free port read from the receiver's log |
| a throughput that swings between two levels with the same binary blamed on the app, when it is the disk syncing the file | `scripts/metrics.py`, which says to time a synced `dd` of the same size first |
| our heavy crates unoptimized in tests: signatures and 3000-act lists made the suite take 66 s instead of 27 s | `opt-level = 1` for `pombo-correio-core` and `pombo-correio-net` in `Cargo.toml` |
| a Portuguese word hidden in a file name or before a hyphen (`origem.bin`, `falhas-x`) | the stricter `PORTUGUESE` pattern in `scripts/guards.py`, with its self-test |
| a missing identity beside an `identity.prev` from another generation resurrects that old identity | `a_missing_identity_is_not_replaced_while_a_previous_copy_exists` in `core/src/identity.rs`; `a_previous_copy_of_another_identity_is_set_aside` in `net/src/data_dir.rs` |
| a FIFO or a hard link at `identity.prev` blocks or truncates the identity save | `a_fifo_at_the_previous_copy_does_not_block_a_save` in `core/src/identity.rs`; `write_whole_refuses_a_name_that_is_not_a_regular_file` in `core/src/regular.rs` |
| an all-zero ML-DSA half is accepted and its signature forged, leaving only Ed25519 | `a_degenerate_mldsa_key_is_refused` in `core/src/hybrid.rs` |
| a signed offer replayed after the receiver restarts is taken again | `the_offers_seen_survive_a_restart` in `net/src/receive.rs` |
| a local edit to the removal wait or validity passes the family seal | `a_tampered_wait_is_caught_and_starts_again` in `net/src/family.rs` |
| a damaged `family-root` lets a file from another family in | `a_damaged_pin_is_reported_and_repaired` in `net/src/family.rs` |
| the family seal outlives the identity it was made for | `an_older_identity_is_set_aside_with_what_depended_on_it` in `net/src/data_dir.rs` |
| another user on the machine reads the received files | `the_data_and_received_folders_are_owner_only` in `net/src/data_dir.rs` |
| the Lean gate passes without Lean or with a `sorry` outside the six printed theorems | `scripts/lean.sh` fails without lake and on sorry; `scripts/test.sh` checks the skip |
| a fixed `sleep` in a script for something that leaves a trace (the receiver noticing a drop) | `scripts/processes.sh` polls the receiver's log under one patience |
| snapshots of signed messages pin everything but the signature, which changes every run | `hedged` in `net/tests/snapshots.rs` |
| pick the LAN before Tailscale (100.64/10 goes through the relay at ~2 MB/s) | `lan_beats_tailscale` in `net/src/discovery.rs` |
| cancellation goes through a separate channel, not the connection being cut | `cancel_reaches_both_sides_through_the_channel` in `net/tests/cancel.rs` |
| `/tmp` is tmpfs (memory): temporary folders go in `/var/tmp` | `scripts/guards.py`, `tmp_in_memory` |
| tokio tests run `multi_thread`, or the cancellation task starves | `scripts/guards.py`, `tokio_flavor` |
| opening a file without checking it is regular (a link reads somewhere else, a FIFO hangs) | `clippy.toml` (`disallowed-methods`) and `only_a_regular_file_within_the_limit_is_read` in `core/src/regular.rs` |
| opening for writing a lock or log that is a FIFO (it hung the start-up, AUD-P2) | `clippy.toml` (`OpenOptions::open`) and `open_with_refuses_what_is_not_a_regular_file_without_blocking` in `core/src/regular.rs` |
| setting aside over an earlier copy (AUD-P1) | `set_aside_never_replaces_an_earlier_copy` in `core/src/regular.rs` |
| timers and `$effect` scattered through the interface (AUD-P9) | `timers_outside_their_zone` in `scripts/guards.py` and `ui/tests/timing.test.ts` |
| a layer importing the one above it (AUD-P10) | `crossed_layers` in `scripts/guards.py` |
| `Trusted`/`Destinations` writing over what another process accepted (AUD-P7) | `two_handles_on_the_same_file_keep_each_others_acceptances` in `net/src/trusted.rs` |
| freeing a port in tests to use it «closed»: another test in parallel takes it with port 0 and gets the wrong file | `scripts/guards.py`, `freed_ports_in_tests` |
| waiting a fixed time instead of for what happens (the timer patch) | `clippy.toml` and `scripts/guards.py`, `fixed_sleeps_in_tests` |
| handing back the limit's token before there is accepted work | `AcceptedWork` in `net/src/limit.rs` (does not compile without the proof) |
| comments in code, scripts or Kotlin go stale and stop nothing (AUD-P8) | `scripts/guards.py`, `comments` and `script_comments` |
| Portuguese creeping back into a repository that is all English (AUD-P23) | `scripts/guards.py`, `portuguese` |
| the first private address taken by text order is a Docker bridge, not the device (S7e) | `net/src/discovery.rs`, `of_every_announced_address_the_one_with_the_wanted_identity_is_chosen` |
| a search by name ended 250 ms after the name, with only an address that never answers (a firewalled IPv6), and sent there (S7e) | `net/src/discovery.rs`, `of_every_announced_address_the_one_with_the_wanted_identity_is_chosen` |
| a cancelled send held for the whole reply deadline so its notice would not be aborted (S7e) | `net/tests/same_content.rs`, `the_notice_reaches_the_right_send` |
| a file already here crossing the network again because only a partial was compared (S7e) | `net/tests/failures.rs`, `a_file_already_here_does_not_cross_again_and_an_iteration_of_it_does` |
| an `as` cast that truncates, or a time subtraction that panics, in product code (S7e) | `Cargo.toml`, `cast_possible_truncation` and `unchecked_time_subtraction` (zero warnings in `scripts/test.sh`) |
| a permission computed from acts before their signatures were checked: a forged appointment let its admin's acts into the list (S7e, found by fuzzing) | `core/src/family.rs`, `an_appointment_with_a_forged_signature_lets_nothing_its_admin_signed_through` |
| a decision or a threat said to be proven by a test that no longer exists (S7e) | `scripts/guards.py`, `decisions_cite_real_tests` |
| a test that removes a JSON field by a name that was later renamed removes nothing and proves nothing (S7e, found by mutation) | `scripts/guards.py`, `unchecked_key_removal` |
| a machine with git's `diff.mnemonicPrefix` wrote the diff as `c/` and `w/`, and `cargo mutants --in-diff` then found nothing and passed (S8) | `scripts/test.sh`, `src-prefix` |
| a part declined before its first byte arrived made the sender give up instead of starting over (S8, one run in five under load) | `relay/tests/sending.rs`, `a_part_declined_before_or_while_it_is_sent_makes_the_sender_start_over` |
| a relay that counted as kept only every 4 MiB told the receiver of a slow upload that the connection had dropped (S8) | `relay/tests/relay.rs`, `a_slow_upload_counts_as_kept_as_time_passes_and_not_only_by_size` |
| a member's old address may belong to another device now, and a confirmed one would get the file meant for the member (S8, found while designing) | `relay/tests/sending.rs`, `another_device_at_the_address_of_the_one_meant_gets_nothing_and_the_file_goes_to_the_relay` |
| an admin the root had removed handed the relay a roster without the removal and was believed (S8, found on rereading, before any release) | `net/src/relayed.rs`, `an_admin_the_root_removed_is_refused_even_leaving_the_removal_out` |
| two saves of the same relay file at once collided on its temporary file, and one answered 500 (S8) | `relay/tests/relay.rs`, `rosters_and_keys_handed_at_once_are_all_saved` |
| every client of the relay spoke plain HTTP, so the network saw fingerprints, sizes and timing and could repeat a request for five minutes (S8, found by an outside review) | `scripts/guards.py`, `relay_in_clear` |
| the metrics, always on, kept every file's name in clear on disk (S8, found by an outside review) | `net/tests/failures.rs`, `the_metrics_on_either_side_never_hold_the_file_name` |
| the transfer was named on the network by the Merkle root of the file's plain bytes, so whoever held the same file could tell it was sent, and the relay read it in each confirmation (S8, found by an outside review) | `net/tests/failures.rs`, `the_files_root_never_names_the_transfer_on_the_network` |
| starting a file over with the same signed offer meets the replay rule: the receiver confirms part 0 unread and refuses part 1 forever (S8, found writing parts) | `relay/tests/collecting.rs`, `a_receiver_that_lost_its_partial_file_between_parts_gets_the_file_from_the_start` |
| one number for the whole family compared two rosters: with equal numbers the first to arrive stayed, and a member could sign a number no other passes (S8, outside review) | `net/src/relayed.rs`, `two_rosters_that_each_know_something_serve_both_in_any_order_until_one_covers_them` and `what_a_member_says_counts_only_against_itself_however_high_its_order` |
| the relay let whoever knew a deposit's id write to it (S8, outside review) | `relay/tests/relay.rs`, `only_who_made_the_deposit_writes_to_it` |
| the relay read up to 64 MiB of each deposit before checking who left it and kept it in memory, counting only the declared size: a stranger could exhaust it (S8, owner and outside review) | `relay/tests/relay.rs`, `a_stranger_reserves_nothing_and_is_refused_before_a_byte_of_what_it_sends_is_read` and `what_a_family_keeps_in_memory_has_a_limit_and_what_ended_gives_it_back` |
| a send that failed forgot the token that withdraws its deposit, which stayed at the relay until the deadline (S8, outside review) | `net/src/outbox.rs`, `what_is_on_its_way_is_there_after_a_restart_until_it_ends` |
| a change in what the relay keeps on disk made the updated relay refuse its own file and not start (S8, seen on the Raspberry Pi) | `net/src/relayed.rs`, `what_a_relay_keeps_of_a_family_has_the_form_the_relays_out_there_wrote`; `relay/src/lib.rs`, `what_a_relay_keeps_of_a_deposit_has_the_form_the_relays_out_there_wrote` |

## Still in prose (they need judgment)

- **Timing sends by name back to back measures mDNS, not Pombo.** A
  responder multicasts a record at most once a second (RFC 6762 §6), so a
  search started less than a second after the previous answer waits for the
  library's second query, at 1 s: 1.3 s instead of 0.35 s to the A10. Space
  them out (S7e).
- **Speed at 2 MB/s = debug build.** Crypto without optimisations is dozens
  of times slower. For real use, release on both sides. (The dev profile
  already optimises the dependencies, but does not match.)
- **Android: `screencap` shows the WebView black** (a hardware layer that
  cannot be captured). To see what is rendered, inspect the DOM through
  DevTools (`adb forward` to the `webview_devtools_remote_<pid>` socket, then
  the DevTools Protocol over WebSocket; Node 22 has a native `WebSocket`).
- **Android blocks incoming connections for apps under battery restriction**
  (some vendor versions): ping passes, the app's port times out. It needs a
  foreground service. To test by hand: `adb shell dumpsys deviceidle whitelist +<pkg>`.
- **Android's `app_data_dir()` is the root `/data/data/<pkg>/`**, not
  `files/`. Received files stay in `<root>/received/`. Inspect with
  `adb shell run-as <pkg>`.
- **mDNS on Android needs a `MulticastLock`**; without it there is no
  discovery, only the direct address.
- **The device list already carries the address: do not rediscover it.**
  The mDNS window is a fixed 3 s (it does not end early when it finds
  something), and paying it before each send delayed everything, on Android
  even the file picker opening. Use `resolve_with_hint`. Keeping addresses
  forces confirming the fingerprint of whoever is there: an IP may have
  changed hands since the listing.
- **Felt slowness: measure which side it is on before changing anything.**
  On Android, logcat gives the exact split: the tap (`input_interaction`), the
  `Intent` firing (`START u0`) and the drawing (`wm_activity_launch_time`).
  Twice in this project the "obvious" cause was the wrong one.
- **A share intent made up by `adb` proves nothing.** The `shell` cannot
  grant a MediaStore URI to another app, so
  `am start -a SEND --grant-read-uri-permission` arrives without permission
  and opening fails, exactly like a bug of ours. Confirm the grant in
  `dumpsys activity permissions | grep -A3 <pkg>`; if it does not show there,
  the test is what is broken. To test for real, drive the **Files** app
  through `uiautomator` (select → Share → Pombo-Correio).
- **`adb shell input tap` only hits with the app in the foreground.** In the
  background DevTools still answers (the WebView survives), which gives the
  illusion that the app is in front, but the tap goes to the home screen.
  Confirm with `dumpsys activity activities | grep topResumedActivity`. And a
  forgotten dialog on top (an "Open with") eats the tap without `uiautomator`
  showing it. **Only the SAF picker needs a real gesture**; for the rest,
  press the button through the DOM via DevTools, which is deterministic.
