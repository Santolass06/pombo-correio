# Threat model

What is protected, from whom, the check that defeats each attack, and what is
**not** defended. Written in S7e (2026-12-10). Each check is a test, a guard, a
fuzz target or a proof; a guard (`decisions_cite_real_tests`) fails if a
cited test is renamed away. "Safer" is measured here as attacks covered by a
check, and an attack without one is listed, not hidden.

## What is protected

1. **The content of a file**: nobody but the chosen recipient reads it, and
   it arrives byte for byte or not at all.
2. **Who may deliver**: nothing is written to disk from a device that was
   neither accepted nor a family member.
3. **The family**: only admins enroll and revoke, a revoked device stops
   being accepted everywhere, and the root on paper outranks every admin.
4. **The device's keys**: never leave it, never readable by other users.
5. **The device itself**: no input from the network hangs it, fills its
   memory or writes outside the folder chosen.

## Who attacks

| Attacker | Can |
|---|---|
| **On the LAN** | see and send any packet, announce any mDNS name, answer for any address |
| **Recording now** | keep every byte for a quantum computer later |
| **A stolen device** | everything its keys can sign, until it is revoked |
| **A hostile member** | everything a member can, including sending lists and offers built by hand |
| **A careless user** | type a wrong name, pick the wrong device, lose the paper |

## Attacks and the check that defeats them

### On the content

| Attack | Defeated by |
|---|---|
| Read a transfer on the wire | XChaCha20-Poly1305 per chunk under a random key wrapped with X-Wing: `wrong_key_does_not_open`, `a_tampered_envelope_does_not_open` |
| Record now, decrypt with a quantum computer | the ML-KEM-768 half of X-Wing (S7c); the vectors in `core/src/xwing.rs` and `against_libcrux` |
| Change a byte in transit | the AEAD and the Merkle root: `tampered_chunk_does_not_open`, `any_altered_bit_or_misplaced_chunk_is_rejected`, `verify_chunk_accepts_the_right_chunk_and_rejects_the_altered_one` |
| Reorder or move chunks | the chunk index is in the nonce and in the hash: `right_chunk_at_wrong_index_is_rejected`, `wrong_index_does_not_open` |
| Cut a transfer short and have it shown | the file is only published when every chunk checked: `truncated_file_is_rejected`, `truncated_sealed_does_not_crash` |
| Lie about the size to wrap a counter | `validate_rejects_a_size_that_wraps_the_counter`, `a_manifest_with_chunks_of_no_bytes_is_refused_without_dividing_by_zero` |
| Steal a device's seed later and open what was recorded before | files are sealed only to a daily key, deleted eight days after the next one; the identity's own key opens no file: `an_envelope_opens_while_its_key_is_held_and_never_after`, `a_key_that_was_the_newest_is_held_for_eight_days_after`, `an_offer_sealed_to_the_identity_and_not_to_a_daily_key_is_refused`. The family list and invitations still use the identity's key |
| Hand the sender a key to read the file | the daily key counts only signed by the identity already confirmed: `a_signed_key_counts_only_for_its_owner_and_as_it_was_signed`, `a_daily_key_not_signed_by_the_destination_sends_nothing` |
| Tell which file is being sent by holding the same one | the file's Merkle root never names the transfer on the network: the URLs carry the offer's random session and the acceptance signs no root (S8): `the_files_root_never_names_the_transfer_on_the_network`, the acceptance vector in `what_was_already_written_still_opens` |
| Weak or malformed public keys | `a_public_key_with_a_weak_or_odd_x25519_half_is_refused`, `a_ciphertext_with_a_low_order_x25519_half_is_refused`, `an_all_zero_ml_kem_half_is_refused` |

### On who may deliver

| Attack | Defeated by |
|---|---|
| A stranger sends a file | `unknown_is_rejected_until_accepted`, `a_sender_not_accepted_does_not_deliver_and_the_exit_code_says_why` |
| Take an accepted device's name | the fingerprint decides, never the name: `the_name_is_cut_but_never_decides_who_may`, `same_name_with_another_key_warns_and_does_not_replace`, `another_device_with_the_same_name_does_not_inherit_the_confirmation` |
| Answer for the destination's address | the identity behind the address is checked: `hint_to_the_wrong_device_is_rejected`, `an_address_counts_only_if_it_answers_with_the_wanted_identity`, `of_every_announced_address_the_one_with_the_wanted_identity_is_chosen` |
| Send to a device nobody confirmed | `unknown_destination_receives_nothing_until_confirmed` |
| Forge a signature or reuse one elsewhere | composite ML-DSA-65 + Ed25519 in separate domains: `a_damaged_signature_or_another_message_context_or_key_fails`, `a_signature_counts_only_in_its_domain`, `the_list_and_the_manifest_have_separate_domains` |
| Cancel someone else's transfer | `only_the_sender_cancels_the_offer_and_by_signing` |
| Speak an older protocol to skip a check | `offer_from_another_version_is_rejected_without_a_card` |
| Replay a signed offer after it was taken | the nonce is taken once and `seen-offers` survives a restart: `the_same_signed_offer_is_taken_once`, `the_offers_seen_survive_a_restart`; the residual is the 4096-nonce window |

### At the relay

| Attack | Check |
|---|---|
| A machine posing as the relay makes a file look kept | `kept_is_believed_only_signed_by_the_confirmed_relay`, `a_relay_other_than_the_one_confirmed_gets_nothing` |
| Someone else reads what waits for a device | `only_the_device_a_deposit_is_for_sees_it_or_reads_it` |
| The relay's records or a watcher tell who sends | `the_receiver_learns_the_sender_and_the_manifest_only_on_opening`; the pass that opens a deposit is the same for the whole family. A relay changed to spy can still match addresses and moments |
| A stranger who knows a member's fingerprint reserves space or fills the relay's memory | only a device the family's roster serves gets the pass, checked before the body is read: `a_stranger_reserves_nothing_and_is_refused_before_a_byte_of_what_it_sends_is_read`, `a_revoked_device_is_left_with_a_pass_that_no_longer_opens`, `what_a_family_keeps_in_memory_has_a_limit_and_what_ended_gives_it_back`, `anyone_sends_only_small_things_and_an_address_has_a_limit_of_requests_at_once` |
| Use a relay for a family its owner never admitted, or with a roster not from an admin | the relay takes a family only by the code its owner gave it (`pombo-relay --family`), and a roster only signed by an admin the root appointed and did not remove; it keeps the root's acts it has seen, so a removed admin gains nothing by leaving its removal out (`an_admin_the_root_removed_is_refused_even_leaving_the_removal_out`), and no revocation is lost to a roster behind the times (`whatever_order_the_rosters_arrive_in_a_revocation_is_never_lost`): `a_roster_counts_only_signed_by_an_admin_the_root_appointed_and_names_no_member`, `the_relay_takes_deposits_and_keys_only_for_the_members_its_family_handed_it`, `an_admins_device_hands_its_family_to_the_relay_and_a_device_it_revokes_is_refused_there` |
| Lead the family to another machine through the public list | the record is only a hint, and an address counts only once the relay proves its pinned key there: `a_record_that_leads_to_another_relay_is_not_followed` |
| Read the home's address in the public list | the record is encrypted and always the same size: `only_who_was_given_the_beacon_reads_the_addresses_and_their_number_does_not_show` |
| Open connections to the relay until nobody else fits | one address holds at most 64 open: `one_address_holds_only_so_many_connections_open_and_gets_a_place_back_when_one_closes`; many addresses together still can |
| Sit between a device and the relay, or read and repeat what passes | TLS 1.3 with X25519MLKEM768 only, to a certificate the relay's pinned identity signed: `a_middleman_who_cannot_sign_the_certificate_with_the_relays_identity_gets_nothing`, `a_link_talks_only_to_the_certificate_it_proved`, `the_link_to_the_relay_offers_only_the_hybrid_post_quantum_exchange`; no relay client is built in clear, a guard in `scripts/guards.py` |
| Someone else withdraws a deposit | `only_the_holder_of_the_token_withdraws_and_that_ends_the_collection` |

### On the family

| Attack | Defeated by |
|---|---|
| A revoked device keeps delivering | `a_revoked_device_does_not_deliver_even_if_accepted_by_hand`, `a_revoked_device_is_refused_before_its_list_is_read` |
| A revoked admin keeps enrolling | `a_revoked_admin_device_does_not_enroll_through_the_exchange`, `a_revoked_devices_key_does_not_renew` |
| Slip acts into a list behind a forged appointment, to fill it to its limit or have it refused elsewhere (found by fuzzing in S7e) | only appointments whose signature checks appoint: `an_appointment_with_a_forged_signature_lets_nothing_its_admin_signed_through`, `an_appointment_not_signed_by_the_root_appoints_nobody` |
| A device that was lost goes on sending and receiving until the admin is found | any member of 48 h suspends it: `a_suspended_device_neither_sends_nor_receives_until_it_is_lifted`, `an_admins_device_can_be_suspended_and_a_suspended_one_suspends_nobody` |
| A thief lifts the suspension of the phone they hold | only whoever suspended it, an admin or the root lifts it: `a_member_does_not_lift_what_another_suspended_and_its_forged_lift_does_not_count` |
| A member fills the list, or freezes the order the admins sign with | one act per member, limited in size and with an order of its own: `a_member_keeps_one_act_and_cannot_touch_the_order_the_admins_sign_with`, `only_a_member_says_something_and_never_more_than_fits` |
| A stolen phone brings its friends in | for 48 h they only send and receive, and revoking the phone takes them out: `revoking_whoever_let_others_in_takes_them_out_unless_an_admin_approved_them`, `nobody_comes_back_after_being_revoked_nor_does_a_device_let_in_more_than_eight` |
| A stolen admin's phone makes the thief's own device an admin | promoting and naming a substitute wait 48 h, are shown on every device and any admin stops them: `any_admin_cancels_a_promotion_and_whoever_is_still_waiting_does_not`, `a_naming_that_still_waits_or_was_cancelled_hands_nothing_over` |
| A substitute takes the family from an admin who is there | it waits the days the admin chose, and the admin stops it: `the_substitute_takes_over_when_no_admin_shows_up_and_does_not_when_one_does`, and the model `TakeOver` in [tla/](tla/README.md) |
| A forged or foreign list | `a_forged_empty_list_is_not_a_family`, `another_family_is_rejected_and_merge_does_not_renew`, `a_list_with_a_broken_entry_is_rejected_whole` |
| Lose acts by merging in an order chosen by the attacker | the merge proved commutative, associative and idempotent in [proofs/](../proofs/README.md), tied to the code by `the_merge_agrees_with_the_lean_model` |
| An admin removes the others at once | removal waits 48 h and the target can cancel: `the_request_only_counts_when_matured_and_the_targets_cancel_always_counts` |
| A stolen admin device | the root on paper removes at once: `the_root_removes_at_once_and_what_they_sign_after_does_not_count` |
| A smudged paper root read wrongly | corrected up to two letters per word, refused beyond, never guessed: `three_or_four_wrong_letters_are_refused_never_miscorrected` |
| The root file guessed offline | Argon2id with deliberately slow parameters: `touching_the_header_breaks_and_excessive_parameters_are_rejected`, `the_file_only_opens_with_the_password_and_says_which_family` |

### On the keys

| Attack | Defeated by |
|---|---|
| Another user on the machine reads them | owner-only files: `saves_owner_only_and_reads_back`, `existing_file_with_loose_mode_is_tightened_to_0600`; the received folder is 0700 when the app creates it: `the_data_and_received_folders_are_owner_only`; the S7c migration is tightened to 0700: `the_pre_s7b_name_is_set_aside_too`; a folder the person chose keeps its mode and `received` may be a link: `a_folder_the_person_chose_keeps_its_mode_and_received_may_be_a_link` |
| A link planted where a key is written | `save_rejects_symlink`, `load_or_create_rejects_symlink` |
| A failed write loses the identity | `write_failure_does_not_erase_the_old_identity` |
| A dependency with a known hole | `cargo audit` and `cargo deny` in `scripts/test.sh` and in the CI |
| Keys used with an unsafe path | `forbid(unsafe_code)` in `core`, `net` and `cli` |

### On the device

| Attack | Defeated by |
|---|---|
| Write outside the chosen folder | `path_traversal_is_neutralized`, `any_received_name_gives_a_file_inside_the_folder`, `symlink_in_place_of_the_partial_does_not_touch_the_target` |
| Overwrite a file already there | `same_name_with_other_content_does_not_erase_the_previous` |
| A body that never ends | `an_endless_answer_is_cut_at_the_limit`, `the_limit_rejects_before_reading_the_body` |
| Too many offers or chunks | `offers_without_chunks_have_a_limit`, `past_the_limit_is_refused_before_anything_is_read` |
| A list built to freeze the panel | `more_acts_than_the_limit_are_refused_before_anything_is_read`, `a_large_or_hostile_list_does_not_freeze_or_break_the_panel` |
| A FIFO where a file is expected | `a_fifo_at_the_lock_does_not_hang`, `a_link_or_a_fifo_is_not_read` |
| Flood with bad requests | `too_many_rejections_from_one_address_wait`, `memory_is_capped_and_forgets_full_buckets_first` |
| A destination that stops answering | `silent_destination_does_not_hold_the_sender` |
| Malformed offers, manifests, acceptances, family lists, paper codes and root files | the six fuzz targets in `net/fuzz/`; the list target also checks that whatever is kept stands on its own when read again strictly |

## Not defended

| Attack | Why not, and what would |
|---|---|
| A stolen device before it is revoked | it holds valid keys; revoking is the defence, and only a family has it. Local acceptance has no remote revoke |
| Seed theft plus a recording of the last eight days | the daily keys still held open those transfers; a shorter window means offers that wait fail more often. The family list and invitations are not covered |
| Traffic analysis on the LAN | sizes and timing are visible, and the mDNS name and fingerprint are announced. Padding costs bandwidth for little; not planned |
| Jamming the Wi-Fi or the LAN | no software defends a medium an attacker can drown |
| Malware inside a file | the content is delivered byte for byte, by design; the person's antivirus is the check |
| Someone with the user's own account on the machine | the operating system's boundary; owner-only files do not stop the owner |
| A hole in the unaudited X-Wing and ML-KEM crates | no audited alternative exists in Rust; the X25519 half still holds against a classical attacker ([decisions](decisions.md)) |
| Timing side channels in the libraries | relied on the libraries' constant-time claims; not measured here |
| A member fills its own family's space at the relay, or a stolen device does until it is revoked | a member may leave files; each family has a space of its own, and what one address may hold is half of it, counted again from zero when the relay restarts because addresses are never written down (`each_family_has_a_space_of_its_own`, `one_address_cannot_fill_the_whole_space_of_a_family`) |
| An admin removed by another admin, not by the root, still hands rosters | the relay sees only the root's acts; the next roster from a standing admin replaces it, and the root's removal shuts it out at once |
| A revoked member still reads the home's address | it keeps the key to the relay's record. The relay serves it nothing, but it can see where the home is until the relay's `beacon` file is moved aside and the others reach the relay again |
| The nodes of the public list see who looks | they learn that an address asked for a record, or published it, and that it uses this list; not what the record says nor whose it is |
| Someone keeps the relay's record out of the public list | the devices go on trying the addresses they know; a fixed address or a rented server does not depend on the list |
| The relay learns each collecting device's fingerprint, sizes and timing | the fingerprint is how a sender finds the key; the name is left out (`a_device_that_comes_back_collects_its_file_whole_and_the_relay_forgets_it`). Sizes and timing would need padding |
| A dishonest relay making a file in parts arrive twice | it can deposit a later part again after the file arrived; the receiver, holding no partial file, declines it and forgets the offer, so part 0 replayed is taken again. The cost is a second copy of a file the person already accepted from that sender |
| A stolen admin device stops the substitute before its suspension got around | it signs with a valid key, and a device that has not heard of the suspension passes it on; the substitute asks again and then nothing stops it (`TakeOver` in [tla/](tla/README.md)) |
| A thief who can unlock the suspended phone and talk a member into lifting it | the others trust the app to have asked for its PIN (S10), and a person can be persuaded |
| Losing the paper and every admin | the family cannot be recovered, by design, unless the admin named a substitute beforehand (S8.4); with none, nobody else holds the root |
