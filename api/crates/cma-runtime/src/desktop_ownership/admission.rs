//! Authority checks for the desktop receiver and its durable floor.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("admission_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct DesktopSession<'a> {
    pub sandbox: &'a str,
    pub runtime: &'a str,
    pub boot: Option<&'a str>,
    pub session: &'a str,
    pub epoch: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct DesktopReceiverIdentity<'a> {
    pub sandbox: &'a str,
    pub generation: u64,
    pub home: Option<&'a str>,
    pub boot: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures desktop_same_session_rule(left, right, matched)))]
pub fn same_desktop_session(left: DesktopSession<'_>, right: DesktopSession<'_>) -> bool {
    left.sandbox == right.sandbox
        && left.runtime == right.runtime
        && match (left.boot, right.boot) {
            (None, None) => true,
            (Some(left), Some(right)) => left == right,
            _ => false,
        }
        && left.session == right.session
        && left.epoch == right.epoch
}

#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures desktop_same_receiver_rule(left, right, matched)))]
pub fn same_desktop_receiver(
    left: DesktopReceiverIdentity<'_>,
    right: DesktopReceiverIdentity<'_>,
) -> bool {
    left.sandbox == right.sandbox
        && left.generation == right.generation
        && match (left.home, right.home) {
            (None, None) => true,
            (Some(left), Some(right)) => left == right,
            _ => false,
        }
        && left.boot == right.boot
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures desktop_owner_scope_rule(owner, receiver, accepted)))]
pub fn desktop_owner_scope(
    owner: DesktopSession<'_>,
    receiver: DesktopReceiverIdentity<'_>,
) -> bool {
    owner.sandbox == receiver.sandbox
        && match owner.boot {
            Some(boot) => boot == receiver.boot,
            None => true,
        }
}

/// A challenge belongs to one Sandbox and runtime, independent of the owner epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures desktop_challenge_target_rule(sandbox, runtime, owner, matched)))]
pub fn desktop_challenge_target(sandbox: &str, runtime: &str, owner: DesktopSession<'_>) -> bool {
    sandbox == owner.sandbox && runtime == owner.runtime
}

/// The lease has time remaining only after a successful, strictly positive clock observation.
#[cfg_attr(verus_keep_ghost, verus_spec(current => ensures desktop_deadline_rule(remaining_ns, current)))]
pub fn desktop_deadline_current(remaining_ns: Option<u128>) -> bool {
    match remaining_ns {
        Some(nanos) => nanos > 0,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures desktop_challenge_capacity_rule(active, accepted)))]
pub fn desktop_challenge_available(active: usize) -> bool {
    active < 16
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures desktop_new_epoch_rule(retained, offered, accepted)))]
pub fn desktop_new_epoch(retained: Option<u64>, offered: u64) -> bool {
    match retained {
        None => true,
        Some(epoch) => offered > epoch,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures desktop_renewal_window_rule(retained, offered, accepted)))]
pub fn desktop_renewal_window(retained: Option<(i64, i64)>, offered: (i64, i64)) -> bool {
    match retained {
        Some((issued, expires)) => offered.0 >= issued && offered.1 >= expires,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures desktop_revoke_rule(retained, receiver, owner, accepted)))]
pub fn desktop_can_revoke(
    retained: Option<(DesktopReceiverIdentity<'_>, DesktopSession<'_>)>,
    receiver: DesktopReceiverIdentity<'_>,
    owner: DesktopSession<'_>,
) -> bool {
    match retained {
        Some((bound_receiver, bound_owner)) => {
            same_desktop_receiver(bound_receiver, receiver)
                && same_desktop_session(bound_owner, owner)
        }
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(confirmed => ensures desktop_retired_rule(retained, owner, confirmed)))]
pub fn desktop_revocation_retained(
    retained: Option<(DesktopSession<'_>, bool)>,
    owner: DesktopSession<'_>,
) -> bool {
    match retained {
        Some((bound, true)) => same_desktop_session(bound, owner),
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(current => ensures desktop_live_floor_rule(retained, receiver, owner, current)))]
pub fn desktop_live_floor(
    retained: Option<(DesktopReceiverIdentity<'_>, DesktopSession<'_>, bool)>,
    receiver: DesktopReceiverIdentity<'_>,
    owner: DesktopSession<'_>,
) -> bool {
    match retained {
        Some((bound_receiver, bound_owner, false)) => {
            same_desktop_receiver(bound_receiver, receiver)
                && same_desktop_session(bound_owner, owner)
        }
        _ => false,
    }
}
