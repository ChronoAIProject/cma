// Decisions over the exact registry entry and input observation.

#[cfg(verus_keep_ghost)]
include!("input_decisions_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LiveInputResolution<'a, T> {
    Connected(&'a T),
    StaleGeneration,
    NotFound,
}

// Rule — Return the original usable entry. A generation or owner refusal is stale, and a dead recorder is stale only for an owner-bound lookup.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures live_input_resolution_rule(observed, owner, result)
))]
pub fn resolve_live_input<'a, T, O>(
    observed: Option<(&'a T, InputStatus)>,
    owner: Option<&O>,
) -> LiveInputResolution<'a, T> {
    match observed {
        Some((entry, InputStatus::Usable)) => LiveInputResolution::Connected(entry),
        Some((
            _,
            InputStatus::WrongGeneration | InputStatus::WrongOwner | InputStatus::ExpiredOwner,
        )) => LiveInputResolution::StaleGeneration,
        Some((_, InputStatus::RecorderEnded)) if owner.is_some() => {
            LiveInputResolution::StaleGeneration
        }
        _ => LiveInputResolution::NotFound,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LiveOwnerObservation<'a, T> {
    Keep(InputStatus),
    LocalCurrent(bool),
    Read(&'a T),
}

// Rule — Keep an already decided input status; on CheckOwner, read the actual bound manager or use the existing unmanaged current default.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures live_owner_observation_rule(status, manager, step)
))]
pub fn live_owner_observation<T>(
    status: InputStatus,
    manager: Option<&T>,
) -> LiveOwnerObservation<'_, T> {
    match (status, manager) {
        (InputStatus::CheckOwner, Some(manager)) => LiveOwnerObservation::Read(manager),
        (InputStatus::CheckOwner, None) => LiveOwnerObservation::LocalCurrent(true),
        (status, _) => LiveOwnerObservation::Keep(status),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LiveInputObservation {
    Published { status: InputStatus, nonce: u64 },
    NoEntry { staged: bool },
}

// Rule — Keep a published entry's original input status and recorder nonce. Only an absent entry uses staged presence.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures live_input_observation_rule(observed, result)
))]
pub fn live_input_observation(observed: LiveInputObservation) -> (InputStatus, Option<u64>) {
    match observed {
        LiveInputObservation::Published { status, nonce } => (status, Some(nonce)),
        LiveInputObservation::NoEntry { staged: true } => (InputStatus::Unpublished, None),
        LiveInputObservation::NoEntry { staged: false } => (InputStatus::Missing, None),
    }
}

// Rule — Report a recovery reason for each unresolved input and no reason for usable input.
#[cfg_attr(verus_keep_ghost, verus_spec(reason =>
    ensures unresolved_live_input_rule(status, reason)
))]
pub fn unresolved_live_input(status: InputStatus) -> Option<&'static str> {
    Some(match status {
        InputStatus::WrongGeneration | InputStatus::WrongConversation => "stale_target",
        InputStatus::WrongOwner
        | InputStatus::CheckOwner
        | InputStatus::ExpiredOwner
        | InputStatus::WrongFence
        | InputStatus::ClosedAtWrongFence
        | InputStatus::ClosedAtOlderFence => "stale_owner",
        InputStatus::Unpublished => "unpublished",
        InputStatus::RecorderEnded | InputStatus::Missing => "missing_receiver",
        InputStatus::SenderClosed => "closed_sender",
        InputStatus::Usable => return None,
    })
}

// Rule — An indexed published entry is available only when its exact input is usable.
#[cfg_attr(verus_keep_ghost, verus_spec(available =>
    ensures published_live_input_available_rule(status, available)
))]
pub fn published_live_input_available(status: Option<InputStatus>) -> bool {
    matches!(status, Some(InputStatus::Usable))
}
