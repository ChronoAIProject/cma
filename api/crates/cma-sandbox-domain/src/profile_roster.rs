//! Agents that a Workspace profile still has to create.

use crate::status::WorkspaceStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("profile_roster_spec.rs");

// Ordinary Rust erases these proof hints. The specification imports Verus's macro.
mod proof_annotations {
    #[allow(unused_macros)]
    macro_rules! proof {
        ($($tokens:tt)*) => {};
    }
    pub(super) use proof;
}

#[allow(unused_imports)]
use proof_annotations::*;

/// One pinned Agent profile.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ProfilePin<'a> {
    pub id: &'a str,
    pub revision: u32,
}

/// How an Agent was admitted.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ProfileAdmission<'a> {
    /// For one position of the profile, with the creation key of that position.
    Position {
        index: usize,
        key: &'a str,
    },
    Trigger,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProfileAgent<'a> {
    pub workspace: &'a str,
    pub profile: ProfilePin<'a>,
    pub admission: ProfileAdmission<'a>,
    pub creation_key: &'a str,
}

/// Rule — Of several equal pins only the first one can be filled by a Trigger.
#[cfg_attr(verus_keep_ghost, verus_spec(first => ensures first_pin_rule(pins, at, first)))]
pub fn first_profile_pin(pins: &[ProfilePin<'_>], at: usize) -> bool {
    if at >= pins.len() {
        return false;
    }
    let mut prior = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            prior <= at < pins.len(),
            forall|i: int| 0 <= i < prior ==> !same_pin(#[trigger] pins@[i], pins@[at as int]),
        decreases at - prior,
    ))]
    while prior < at {
        if pins[prior].id == pins[at].id && pins[prior].revision == pins[at].revision {
            return false;
        }
        prior += 1;
    }
    true
}

/// Rule — An Agent fills a pin with the same Workspace and profile revision, by its exact position or by a Trigger on the first equal pin.
#[cfg_attr(verus_keep_ghost, verus_spec(filled => ensures filled_pin_rule(workspace, pins, at, agent, filled)))]
pub fn profile_pin_filled(
    workspace: &str,
    pins: &[ProfilePin<'_>],
    at: usize,
    agent: &ProfileAgent<'_>,
) -> bool {
    if at >= pins.len()
        || agent.workspace != workspace
        || agent.profile.id != pins[at].id
        || agent.profile.revision != pins[at].revision
    {
        return false;
    }
    match agent.admission {
        ProfileAdmission::Position { index, key } => index == at && agent.creation_key == key,
        ProfileAdmission::Trigger => {
            let prefix = [
                b't', b'r', b'i', b'g', b'g', b'e', b'r', b'-', b'p', b'r', b'o', b'f', b'i', b'l',
                b'e', b':',
            ];
            agent.creation_key.as_bytes().starts_with(&prefix) && first_profile_pin(pins, at)
        }
        ProfileAdmission::Other => false,
    }
}

/// Rule — A Ready Workspace waits while any pin has no Agent. Other Workspaces do not wait.
#[cfg_attr(verus_keep_ghost, verus_spec(pending => ensures pending_pins_rule(status, workspace, pins, agents, pending)))]
pub fn profile_pins_pending(
    status: WorkspaceStatus,
    workspace: &str,
    pins: &[ProfilePin<'_>],
    agents: &[ProfileAgent<'_>],
) -> bool {
    if !matches!(status, WorkspaceStatus::Ready) {
        return false;
    }
    let mut at = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            status is Ready,
            at <= pins.len(),
            forall|i: int| 0 <= i < at ==> !#[trigger] empty_pin(workspace, pins@, i, agents@),
        decreases pins.len() - at,
    ))]
    while at < pins.len() {
        let mut seen = 0;
        let mut filled = false;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant
                at < pins.len(),
                seen <= agents.len(),
                filled ==> !empty_pin(workspace, pins@, at as int, agents@),
                !filled ==> forall|i: int| 0 <= i < seen ==> !pin_filled(workspace, pins@, at as int, #[trigger] agents@[i]),
            decreases agents.len() - seen,
        ))]
        while seen < agents.len() && !filled {
            filled = profile_pin_filled(workspace, pins, at, &agents[seen]);
            seen += 1;
        }
        if !filled {
            proof! {
                assert(empty_pin(workspace, pins@, at as int, agents@));
            }
            return true;
        }
        at += 1;
    }
    false
}
