//! Registry selection after recording is staged, while the caller holds its lock.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("start_agent_publication_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegistryPublication {
    AlreadyPublished,
    ReadStaged,
    RemoveStaged,
    NotAttached,
}

/// Rule — The exact published entry has priority, even when its input has
/// closed. Without it, only the exact staged entry can be removed to activate.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures registry_publication_result(published, staged, action),
))]
pub fn registry_publication(
    published: Option<(bool, bool)>,
    staged: Option<bool>,
) -> RegistryPublication {
    use RegistryPublication::*;
    match (published, staged) {
        (Some((true, true)), _) => AlreadyPublished,
        (Some(_), _) => NotAttached,
        (None, None) => ReadStaged,
        (None, Some(true)) => RemoveStaged,
        (None, Some(false)) => NotAttached,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegistryActivation {
    ReadTask,
    TakeActivation,
    SendActivation,
    Install,
    Abort,
}

/// Rule — A closed sender suppresses the recorder observation. A live
/// recorder may publish without a channel or after its activation send applies.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures registry_activation_result(sender_open, recorder_running, activation, action),
))]
pub fn registry_activation(
    sender_open: bool,
    recorder_running: Option<bool>,
    activation: Option<Option<Option<bool>>>,
) -> RegistryActivation {
    use RegistryActivation::*;
    if !sender_open {
        return Abort;
    }
    match recorder_running {
        None => return ReadTask,
        Some(false) => return Abort,
        Some(true) => {}
    }
    match activation {
        None => TakeActivation,
        Some(Some(None)) => SendActivation,
        Some(Some(Some(false))) => Abort,
        Some(_) => Install,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegistryPublishedRead {
    ReadOwner,
    Accept,
    Refuse,
}

/// Rule — Read owner currentness only for the original published
/// conversation and generation. An unowned exact entry is already eligible.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures registry_published_read_result(expected, observed, current, action),
))]
pub fn registry_published_read(
    expected: (&str, u64),
    observed: Option<(&str, u64, bool, bool)>,
    current: Option<bool>,
) -> RegistryPublishedRead {
    use RegistryPublishedRead::*;
    match observed {
        Some((conversation, generation, true, owned))
            if conversation == expected.0 && generation == expected.1 =>
        {
            match (owned, current) {
                (false, _) | (true, Some(true)) => Accept,
                (true, None) => ReadOwner,
                (true, Some(false)) => Refuse,
            }
        }
        _ => Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegistryVerifiedPlacement {
    CheckWatermark,
    Recover,
    Refuse,
}

/// Rule — A verified attach must still be placed to the exact Agent and
/// Sandbox. Only the matching lost recorder can bypass the watermark check.
#[cfg_attr(verus_keep_ghost, verus_spec(route =>
    ensures registry_verified_placement_result(expected, placement, requested, lost, route),
))]
pub fn registry_verified_placement(
    expected: (&str, &str),
    placement: Option<(&str, &str)>,
    requested: (&str, u64, u64),
    lost: Option<(Option<&str>, u64, u64, bool)>,
) -> RegistryVerifiedPlacement {
    use RegistryVerifiedPlacement::*;
    match placement {
        Some((agent, sandbox)) if agent == expected.0 && sandbox == expected.1 => {}
        _ => return Refuse,
    }
    if matches!(lost, Some((Some(conversation), generation, fence, true))
        if conversation == requested.0 && generation == requested.1 && fence == requested.2)
    {
        Recover
    } else {
        CheckWatermark
    }
}
