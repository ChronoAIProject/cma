use crate::desktop_admission::{
    desktop_challenge_target_rule, desktop_deadline_rule, desktop_live_floor_rule,
    desktop_same_session_rule,
};
use crate::desktop_floor_observation::confirm_reservation_rule;

verus! {

pub open spec fn confirmation_challenge_rule(remaining: Option<u128>, sandbox: &str, runtime: &str, owner: DesktopSession<'_>, current: bool) -> bool {
    current <==> desktop_deadline_rule(remaining, true) && desktop_challenge_target_rule(sandbox, runtime, owner, true)
}

pub open spec fn confirmation_live_rule(
    poisoned: bool, remaining: Option<u128>,
    retained: Option<(DesktopReceiverIdentity<'_>, DesktopSession<'_>, bool)>,
    receiver: DesktopReceiverIdentity<'_>, owner: DesktopSession<'_>, live: bool,
) -> bool {
    live <==> !poisoned && desktop_deadline_rule(remaining, true) && desktop_live_floor_rule(retained, receiver, owner, true)
}

pub open spec fn confirmation_renewal_prior_rule(previous: DesktopSession<'_>, offered: DesktopSession<'_>, allowed: bool) -> bool {
    desktop_same_session_rule(previous, offered, allowed)
}

pub open spec fn confirmation_takeover_effects_rule(observed: DesktopTakeover, effects: ConfirmationFencePlan) -> bool {
    &&& (effects is Refuse) <==> observed is Stale
    &&& (effects is ClearAndRefuse) <==> observed is ClearDeadlineAndRefuse
    &&& effects matches ConfirmationFencePlan::ClearAndRefuse(action) ==> action is ClearDeadline
    &&& effects matches ConfirmationFencePlan::Advance(steps) ==> {
        &&& steps@[0] is ClearDeadline
        &&& steps@[1] matches ConfirmationFenceEffect::SetRevision(next) && observed == DesktopTakeover::Advance(next)
        &&& steps@[2] is ClearChallenges
        &&& steps@[3] is Notify
    }
}

pub open spec fn confirmation_tombstone_rule<R, O>(pending: bool, receiver: R, owner: O, record: Option<ConfirmationRecord<R, O>>) -> bool {
    &&& (record is Some) <==> pending
    &&& record matches Some(row) ==> row.version == 1 && row.receiver == receiver && row.owner == owner && row.retired
}

pub open spec fn confirmation_record_rule<R, O>(receiver: R, owner: O, record: ConfirmationRecord<R, O>) -> bool {
    &&& record.version == 1
    &&& record.receiver == receiver
    &&& record.owner == owner
    &&& !record.retired
}

pub open spec fn confirmation_install_rule<T>(mode: ConfirmMode, deadline: T, reserved: bool, update: (Option<T>, bool)) -> bool {
    &&& update.0 == Some(deadline)
    &&& confirm_reservation_rule(mode, reserved, update.1)
}

pub open spec fn confirmation_expiry_rule(challenge: Option<u128>, prior: Option<u128>, mode: ConfirmMode, ended: bool) -> bool {
    !ended <==> desktop_deadline_rule(challenge, true) && (mode is Fresh || desktop_deadline_rule(prior, true))
}

pub open spec fn confirmation_challenge_receipt_rule<T>(nonce: T, valid_for: u64, receipt: (T, u64)) -> bool {
    &&& receipt.0 == nonce
    &&& receipt.1 == valid_for
}

pub open spec fn confirmation_prior_lease_rule<T>(window: &Option<T>, present: bool) -> bool {
    !present <==> window is None
}

pub open spec fn confirmation_marker_effects_rule<P>(path: P, effects: [FloorMarkerEffect<'_, P>; 2]) -> bool {
    &&& effects@[0] matches FloorMarkerEffect::Write { path: selected, bytes } && selected == path && bytes@ == b"cma-desktop-owner-v1\n"@
    &&& effects@[1] matches FloorMarkerEffect::SyncParent(selected) && selected == path
}

pub open spec fn confirmation_floor_effects_rule<P>(bytes: &[u8], temporary: P, target: P, effects: [FloorSaveEffect<'_, P>; 3]) -> bool {
    &&& effects@[0] matches FloorSaveEffect::Write(data) && data@ == bytes@
    &&& effects@[1] is SyncFile
    &&& effects@[2] matches FloorSaveEffect::Rename { from, to } && from == temporary && to == target
}

pub open spec fn confirmation_floor_paths_rule(paths: (&str, &str)) -> bool {
    &&& paths.0@ == "activated"@
    &&& paths.1@ == "floor.json"@
}

pub open spec fn confirmation_prior_clock_rule(challenge: Option<u128>, mode: ConfirmMode, next: bool) -> bool {
    next <==> (mode is Renewal && desktop_deadline_rule(challenge, true))
}

pub open spec fn confirmation_removed_nonce_rule<T>(observed: Option<T>, challenge: Result<T, ()>) -> bool {
    &&& (challenge is Err) <==> observed is None
    &&& challenge matches Ok(held) ==> observed == Some(held)
}

}
