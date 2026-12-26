use crate::protocol::Rejection;

pub const NEWCOMERS_LET_NOBODY_IN: &str = "a device lets others in only after 48 hours in the family, or once an admin approves it";

pub fn for_receiver(r: Rejection) -> &'static str {
    match r {
        Rejection::DifferentVersion => "the two apps are different versions: update the older one",
        Rejection::InvalidSignature => "the offer's signature does not match",
        Rejection::NotForMe => "the offer was not for this device",
        Rejection::InvalidManifest => "the file description arrived damaged",
        Rejection::NotYetAccepted => "a device not yet accepted tried to send",
        Rejection::Busy => "this file is already being received on another connection: try again shortly",
        Rejection::Full => "too many transfers are running: try again shortly",
        Rejection::Unknown => "chunks arrived for a transfer that was no longer expected",
        Rejection::Cancelled => "cancelled",
        Rejection::NotSaved => "could not save the file",
        Rejection::Changed => "what had already arrived was changed or deleted: send again",
        Rejection::Mismatch => "a chunk arrived that does not match: try sending again",
        Rejection::OutOfOrder => "the chunks did not start where they should: try sending again",
        Rejection::Dropped => "the connection to the sender dropped: you can ask again",
        Rejection::WentSilent => "the sender stopped responding: you can ask again",
        Rejection::Internal => "it failed on this device's side",
        Rejection::Revoked => "a device revoked by the family tried to send",
        Rejection::AlreadyInFamily => "an invitation arrived, but this device is already in a family",
        Rejection::NotMember => "a device outside the family tried to exchange the list",
        Rejection::NoSpace => "there is not enough space for this file",
        Rejection::Asking => "waiting for you to say whether you want it",
        Rejection::Declined => "you did not want this file",
        Rejection::Suspended => "a device suspended by the family tried to send",
        Rejection::UnknownCode => "refused",
    }
}

pub fn for_sender(r: Rejection) -> &'static str {
    match r {
        Rejection::DifferentVersion => "the destination has a different version of the app: update the older one",
        Rejection::InvalidSignature => "the destination did not recognise this device's signature",
        Rejection::NotForMe => "the destination no longer holds the key this was sealed to: send again",
        Rejection::InvalidManifest => "the destination could not read the file description",
        Rejection::NotYetAccepted => "the destination has not accepted this device yet",
        Rejection::Busy => "the destination is already receiving this file on another connection: try again shortly",
        Rejection::Full => "the destination is busy (too many transfers or requests): try again shortly",
        Rejection::Unknown => "the destination was no longer expecting it: send again",
        Rejection::Cancelled => "cancelled at the destination",
        Rejection::NotSaved => "the destination could not save the file: does it have space?",
        Rejection::Changed => "what had already reached the destination changed: send again",
        Rejection::Mismatch => "a chunk reached the destination damaged: send again",
        Rejection::OutOfOrder => "the destination expected another chunk: send again",
        Rejection::Dropped => "the connection to the destination dropped: you can try sending again",
        Rejection::WentSilent => "the destination considered the send stalled: you can try sending again",
        Rejection::Internal => "it failed on the destination's side",
        Rejection::Revoked => "this device was revoked by the destination's family",
        Rejection::AlreadyInFamily => "that device is already in a family",
        Rejection::NotMember => "that device does not recognise this one as a family member",
        Rejection::NoSpace => "the destination does not have enough space for this file: nothing was sent",
        Rejection::Asking => "waiting for the other device to say whether it wants it",
        Rejection::Declined => "the other device did not want this file",
        Rejection::Suspended => "this device is suspended by the destination's family: whoever suspended it or an admin can lift that",
        Rejection::UnknownCode => "the destination refused for a reason this version does not know: update the app",
    }
}

impl std::fmt::Display for Rejection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(for_receiver(*self))
    }
}

impl std::error::Error for Rejection {}

pub fn not_enough_space(file: &str, missing: u64) -> String {
    let mb = missing.div_ceil(1_000_000);
    format!("not enough space for «{file}»: free {mb} MB more and ask for it again")
}

pub const THEY_ARE_OLDER: &str = "that device has an older version of the app: update it there";
pub const THIS_ONE_IS_OLDER: &str = "this device has an older version of the app than that one: update it here";

pub const KEY_NOT_PROVEN: &str = "the destination did not prove its encryption key: nothing was sent";

pub const RELAY_DOES_NOT_KNOW_THIS_DEVICE: &str = "the relay does not know this device as one of the family: an admin's device has to reach the relay once";
pub const RELAY_DOES_NOT_KNOW_THE_FAMILY: &str = "the relay does not know that device's family: an admin's device has to reach the relay once";
pub const RELAY_WITHOUT_ROOM: &str = "the relay has no room for this file now: send it again when what waits there was collected";
pub const GUESTS_NOT_LET_IN: &str = "the family's relay lets no guests in: whoever keeps it starts it with --guests";
pub const RELAY_NOT_SEEN_FROM_OUTSIDE: &str = "the relay does not know yet how it is reached from outside the home: try again in a few minutes, or whoever keeps it starts it with --public";
pub const TOO_LARGE_FOR_A_GUEST: &str = "a guest receives at most 2 GB: this file is larger";
pub const NO_RELAY_FOR_A_GUEST: &str = "a link needs the family's relay, and the family has none";
pub const ONE_LINK_AT_A_TIME: &str = "another link is still being made: wait for it or cancel it";
pub const NOT_ON_MOBILE_DATA: &str = "this file is large and only mobile data is on: make the link on Wi-Fi, or allow large files on mobile data in Settings";
pub const LINK_ENDED: &str = "the link ended before the whole file was at the relay: make another";
pub const NOT_AT_THE_RELAY: &str = "the relay has never seen that device: open it once where it can reach the relay";
pub const AWAY_TOO_LONG: &str = "that device has been away for over a week: nothing was sent, it would not be able to open it";
pub const RELAY_NOT_PROVEN: &str = "that is not the relay confirmed on this device: nothing was left there";
pub const NOT_COLLECTED: &str = "the destination did not collect it from the relay in time: send it again";
pub const NEVER_KNOWN: &str = "the relay did not answer for over a week: whether the file was collected is not known";
pub const STARTED_OVER_TOO_OFTEN: &str = "the destination lost what it had received of this file more than once: send it again";
pub const ANOTHER_DEVICE_ANSWERED: &str = "another device answered at that address";
pub const PART_KEPT: &str = "kept at the relay; keep this device on until the rest is collected";
pub const KEPT_AT_THE_RELAY: &str = "kept at the relay: this device may be switched off";

pub const NO_CONNECTION: &str = "could not connect to the destination: is it open and on the same network?";
pub const TOOK: &str = "the destination took too long to respond";
pub const CONNECTION_ENDED: &str = "the connection to the destination ended: you can try sending again";
pub const INVALID_ACCEPTANCE: &str =
    "the destination answered with an acceptance that does not match the file: nothing was sent";
pub const STOPPED: &str = "the destination stopped responding: you can try sending again";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rejection_prints_the_receivers_sentence() {
        assert_eq!(Rejection::Busy.to_string(), for_receiver(Rejection::Busy));
        assert!(!Rejection::Busy.to_string().is_empty());
    }

    #[test]
    fn the_codes_on_the_wire_do_not_change() {
        let everyone = [
            (Rejection::DifferentVersion, "different_version"),
            (Rejection::InvalidSignature, "invalid_signature"),
            (Rejection::NotForMe, "not_for_me"),
            (Rejection::InvalidManifest, "invalid_manifest"),
            (Rejection::NotYetAccepted, "not_yet_accepted"),
            (Rejection::Busy, "busy"),
            (Rejection::Full, "full"),
            (Rejection::Unknown, "unknown"),
            (Rejection::Cancelled, "cancelled"),
            (Rejection::NotSaved, "not_saved"),
            (Rejection::Changed, "changed"),
            (Rejection::Mismatch, "mismatch"),
            (Rejection::OutOfOrder, "out_of_order"),
            (Rejection::Dropped, "dropped"),
            (Rejection::WentSilent, "went_silent"),
            (Rejection::Internal, "internal"),
            (Rejection::Revoked, "revoked"),
            (Rejection::Suspended, "suspended"),
            (Rejection::AlreadyInFamily, "already_in_family"),
            (Rejection::NotMember, "not_member"),
            (Rejection::NoSpace, "no_space"),
            (Rejection::Asking, "asking"),
            (Rejection::Declined, "declined"),
        ];
        assert_eq!(everyone.len(), Rejection::ALL.len(), "a code without its wire name here");
        for (r, name) in everyone {
            assert_eq!(serde_json::to_value(r).unwrap(), name);
            assert_eq!(serde_json::from_value::<Rejection>(name.into()).unwrap(), r);
            assert!(!for_receiver(r).is_empty() && !for_sender(r).is_empty());
        }
        assert_eq!(serde_json::from_value::<Rejection>("from_tomorrow".into()).unwrap(), Rejection::UnknownCode);
    }
}
