# Feature map

What the app does, as seen by whoever uses it: how each thing is reached and
what proves it works. It is the shared vocabulary of a request («the
invitation card») and the starting point to try it:
`python3 -I scripts/app.py start`, then `press`, `snapshot` and `screenshot`
([RUNNING.md](../RUNNING.md)).

Every named proof exists in the file given; `scripts/guards.py` checks it.

## Sending

| Feature | How it is reached | Locked by |
|---|---|---|
| the app opens with the interface loaded | open the app | `scripts/drive.py` (waits for the tabs) |
| see the devices on the network | Send: the family's devices first, then «On this network» | `lan_beats_tailscale` in `net/src/discovery.rs` |
| send a file, byte for byte | Send → a device → choose the file | `file_crosses_the_network_byte_for_byte` in `cli/tests/e2e.rs` |
| the list already carries the address (no new search) | Send → a device | `right_hint_skips_the_search` in `net/tests/address_hint.rs` |
| compare the safety number the first time | the first send to a destination | `unknown_destination_receives_nothing_until_confirmed` in `net/tests/confirmed_destination.rs` |
| accept a device that wants to send | the «wants to send» card on the receiving side | `unknown_is_rejected_until_accepted` in `net/tests/acceptance.rs` |
| find and open a received file (Android) | the Downloads folder, or Files → Open | `scripts/android.sh` |
| share from another app (Android) | Files → Share → Pombo-Correio | `scripts/android-send.sh` |

## Settings

| Feature | How it is reached | Locked by |
|---|---|---|
| a file is asked about before it arrives, with yes, no, or yes for ten minutes | the «wants to send you» card, on any tab | `asking_run` in `scripts/drive.py` |
| a file waiting at the relay is asked about too, and a no deletes it there | the same card | `what_waits_at_the_relay_is_asked_about_and_a_no_reaches_the_sender_and_deletes_it` in `relay/tests/collecting.rs` |
| the person's name beside the device's, at once on the network, and the family is told when it changes | Settings → Your name | `a_member_that_changed_its_name_is_told_once_with_the_name_it_had` in `net/src/trusted.rs` |
| receive without asking, from chosen devices (the simple mode) | Settings → Receive without asking | `a_device_chosen_in_the_simple_mode_is_not_asked_about_from_then_on` in `ui/src-tauri/src/settings.rs` |
| a file of 100 MB or more asks before using mobile data, sending and receiving | the «over mobile data?» card; Settings → Use mobile data without asking | `choices_run` in `scripts/drive.py` |
| what arrives goes to Downloads, or to the folder chosen | Settings → Where files are kept | `what_arrives_goes_to_the_folder_chosen_or_else_to_the_usual_one` in `net/src/receive.rs` |
| the space the app takes, and clearing files that stopped halfway | Settings → Space the app takes | `clearing_deletes_only_what_stopped_arriving_and_says_what_is_left` in `ui/src-tauri/src/settings.rs` |
| a notice when somebody wants to send, and when a file arrived, while the app is not in front (Android and the computer) | nothing to do; Settings → Notices turns them off | `a_question_is_noticed_and_taken_down_when_it_ends_and_progress_is_not` in `ui/src-tauri/src/notices.rs`, `ui/tests/notice.test.ts`, `asking_run` in `scripts/drive.py` (what the desktop was told, read from its bus), and `scripts/android-relay.sh` |
| a newer version is offered once a day, and installed only if it carries our signature and says its version | the «is out» card, on any tab: «Install» or «Later»; Settings → Look for updates, and Install updates without asking | `scripts/updates.py`, and `an_old_version_under_a_new_number_is_said_not_to_be_ours` in `ui/src-tauri/src/updates.rs` |
| receive with the app swiped away (Android) | Settings → Receive with the app closed | `scripts/android-relay.sh` |
| the app in Portuguese or English, following the system or as chosen, notices included | nothing to do; Settings → Language | `ui/tests/language.test.ts`, `language_run` in `scripts/drive.py`, and `scripts/android-relay.sh` |
| the first time, one screen says how the app will work | open the app: «Use these», or «Customise» for the settings | `setup_run` in `scripts/drive.py`, and `being_set_up_turns_on_nothing_else` in `ui/src-tauri/src/settings.rs` |
| large text, contrast in both themes, names for the screen reader, and the whole app by keyboard | Settings → Large text; the rest is always so | `setup_run` in `scripts/drive.py`, which audits each screen |
| light or dark, as the system or as chosen | Settings → Theme | `setup_run` in `scripts/drive.py` |
| block a device, even one of the family | Settings → Block a device | `a_blocked_device_does_not_pass_even_when_it_was_accepted` in `net/src/trusted.rs` |
| hide from strangers on the network | Settings → Hide from strangers | `a_hidden_device_is_named_only_to_its_family_and_marked_anew_each_time` in `net/src/discovery.rs` |

## Files and family

| Feature | How it is reached | Locked by |
|---|---|---|
| resume where it stopped | send the same file again | `resume_from_aligned_partial_arrives_identical` in `net/tests/failures.rs` |
| a file for a device that is away is kept at the relay | Send → a device shown as «Away»; the card ends in «Kept at the relay» | `a_file_sent_to_a_device_that_is_away_is_kept_whole_at_the_relay` in `relay/tests/sending.rs` |
| a file for a device that is off waits at the relay and arrives when it is back | `pombo send FILE "<number>" --relay ADDRESS`, and `pombo receive --relay ADDRESS` on the other | `a_file_for_a_device_that_is_off_waits_at_the_relay_and_arrives_when_it_comes_back` in `cli/tests/e2e.rs` |
| only the device a file is for sees it waiting or reads it at the relay | nothing to do: the terminal proves itself on each request | `only_the_device_a_deposit_is_for_sees_it_or_reads_it` in `relay/tests/relay.rs` |
| a file larger than the relay takes goes in parts and arrives whole | nothing to do: the terminal says «part N of M» and to keep the device on | `a_file_larger_than_the_relay_takes_goes_in_parts_and_arrives_whole` in `relay/tests/collecting.rs` |
| the relay serves only the family its owner admitted, and a revoked device is refused there | `pombo family status` shows the code; `pombo-relay --family CODE` once; an admin's device running `pombo receive --relay ADDRESS` hands the members over | `an_admins_device_hands_its_family_to_the_relay_and_a_device_it_revokes_is_refused_there` in `relay/tests/collecting.rs` |
| the admin chooses the family's relay once and every member follows it | `pombo family relay ADDRESS --confirm "<the relay's number>"`, or Settings → My family → Relay → Check → «They match» | `a_member_follows_the_relay_the_family_chooses_and_moves_with_it` in `relay/tests/collecting.rs` |
| what the sender was told is kept survives a power cut at the relay | nothing to do | `scripts/power-cut.sh` |
| away from home, a device finds the relay at its new address | nothing to do, once the router forwards the port: `pombo-relay` announces itself | `a_member_finds_the_relay_at_its_new_address_and_so_does_what_it_sends` in `relay/tests/finding.rs` |
| the relay can have a domain of its own | the admin writes `relay.example.org:53912` as the relay's address | `a_relay_with_a_domain_is_found_by_its_name_when_its_address_no_longer_answers` in `relay/tests/finding.rs` |
| a send that waits, or was cut by closing the app, goes on when it opens again | nothing to do: the card is still there | `a_send_cut_by_closing_the_app_is_sent_again_and_leaves_nothing_behind` in `relay/tests/collecting.rs` |
| the sender learns that a kept file was collected, or was not in time | Files: «The other device collected it from the relay» | `the_sender_learns_after_a_restart_what_became_of_a_kept_file` in `relay/tests/collecting.rs` |
| with neither the device nor the relay in reach, the send waits and goes on by itself | the card says «Waiting», with Cancel | `a_send_waits_until_the_relay_answers_and_can_be_cancelled_meanwhile` and `a_deposit_whose_network_drops_waits_for_it_and_goes_on_from_where_it_was` in `relay/tests/sending.rs` |
| only the relay confirmed on this device is believed | `--relay-confirm "<the relay's number>"` the first time | `kept_is_believed_only_signed_by_the_confirmed_relay` in `relay/tests/sending.rs` |
| a file that does not fit is refused before it starts | send to a device without space | `a_file_that_does_not_fit_is_refused_before_any_chunk_and_says_how_much_is_missing` in `net/tests/same_content.rs` |
| the same file is not duplicated | send twice | `resending_the_same_file_does_not_duplicate_it` in `cli/tests/e2e.rs` |
| cancel, from either side | Files → Cancel | `cancel_reaches_both_sides_through_the_channel` in `net/tests/cancel.rs` |
| cancel what already waits at the relay | Files → Cancel on a card that says «Kept» | `what_waits_at_the_relay_is_cancelled_there_too_even_if_the_relay_answers_only_later` in `relay/tests/collecting.rs`; `relay` in `scripts/drive.py` |
| progress reaches the end of the file | Files | `the_last_progress_covers_the_whole_file` in `net/tests/failures.rs` |
| a finished card does not go back ([the states](statechart.md)) | Files | `ui/tests/statechart.test.ts` |
| a lost device is suspended by any member of 48 h, and lifted by whoever did it, an admin or the root | Settings → My family → Members; `pombo family suspend`, `lift`, `members-suspend` | `a_suspended_device_neither_sends_nor_receives_until_it_is_lifted` in `net/tests/family.rs`; `suspended` in `scripts/drive.py` |
| with no admin near, a member lets a device in after comparing the number; an admin approves it later | Settings → My family → Enroll a device; `pombo family enroll`, `approve` | `with_no_admin_near_a_member_lets_a_device_in_and_the_admin_learns_it_later` in `net/tests/invitation.rs` |
| a device asks to be an admin; an admin makes it one, after 48 h in which any admin can stop it | Settings → My family → If the admin is gone; `pombo family ask`, `promote`, `cancel NAME` | `a_phone_asks_an_admin_says_yes_and_after_two_days_it_is_one` in `net/src/family.rs`; `substitute` in `scripts/drive.py` |
| a substitute takes over when the admins are gone and none objects, or at once from another admin or the root | Settings → My family → If the admin is gone; `pombo family substitute`, `take-over`, `hand-over` | `the_substitute_takes_over_when_no_admin_shows_up_and_does_not_when_one_does` in `net/src/family.rs` |
| the family warns three weeks before it expires for lack of an admin | a card on every tab; `pombo family status` | `the_family_says_it_will_expire_three_weeks_before` in `net/src/family.rs` |
| a suspension or any other change in the list goes out at once to the devices around | nothing to do | `a_change_in_the_list_goes_out_without_waiting_for_the_next_round` in `net/src/exchange.rs` |
| when two apps are too far apart to talk, the one to update is named | send, or search for a device | `the_side_that_is_behind_is_named_whichever_it_is` in `net/tests/compatibility.rs` |
| a full disk at the destination is reported | send to a destination with no space | `full_disk_at_destination_exits_with_error_code` in `cli/tests/e2e.rs` |

## Family

| Feature | How it is reached | Locked by |
|---|---|---|
| create the family, with the root on paper or in a file | Family → Create family | `family_run` in `scripts/drive.py` |
| the family page shows the screen its drawing says ([the states](statechart.md)) | Settings → My family | `ui/tests/statechart.test.ts` |
| enroll a device (the invitation) | Family → Enroll a device; on the other side, the invitation card | `invitation_run` in `scripts/drive.py` |
| a member sends without comparing numbers | send between two members | `a_member_passes_without_question_or_comparison` in `net/tests/family.rs` |
| revoke a device | Family → Revoke | `a_revoked_device_does_not_deliver_even_if_accepted_by_hand` in `net/tests/family.rs` |
| the periodic list exchange | by itself, between members in sight | `invite_accept_and_exchange_lists` in `net/tests/invitation.rs` |
| the «no member recognises this device» warning, and leaving | Family, when the copy is from a removed admin | `a_removed_admins_old_copy_warns_and_lets_leave` in `net/tests/invitation.rs` |
| only a signed refusal counts towards that warning | (under the warning) | `only_a_signed_refusal_marks_the_family_unknown` in `net/tests/family_rules.rs` |
| a removed admin leaves | Family → Leave | `a_removed_admin_key_can_leave` in `net/tests/family_rules.rs` |
| an identity from an earlier version is set aside, with what depended on it, and the window says so | open the app after updating | `migration_run` in `scripts/drive.py` |
| a family list that cannot be read is explained, and the way out is there | open the app with a damaged `family.json` | `broken_family_run` in `scripts/drive.py` |
| a reinstalled device takes the place of its old key, or stays beside it as another | the card when a known name shows another number; `pombo send --replaces` | `replaced_run` in `scripts/drive.py`, `a_reinstalled_destination_takes_the_place_of_its_old_key_when_told_so` in `cli/tests/e2e.rs` |
| an identity that cannot be read is explained in the window, without touching it | open the app with a damaged identity | `broken_identity_run` in `scripts/drive.py` |

## Settings

| Feature | How it is reached | Locked by |
|---|---|---|
| this device's safety number | Settings tab | `invitation_run` in `scripts/drive.py` |
