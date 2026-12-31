#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LaunchEpochField {
    Absent,
    Integer(i64),
    Malformed,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LaunchEpochError {
    Invalid,
    Exhausted,
}

/// Rule — A numbered predecessor needs a positive stored epoch, and repair advances it once.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_epoch_rule(field, numbered, result)))]
pub fn launch_epoch(field: LaunchEpochField, numbered: bool) -> Result<i64, LaunchEpochError> {
    let previous = match field {
        LaunchEpochField::Absent if !numbered => 0,
        LaunchEpochField::Integer(epoch) if epoch > 0 => epoch,
        _ => return Err(LaunchEpochError::Invalid),
    };
    previous.checked_add(1).ok_or(LaunchEpochError::Exhausted)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LaunchLineage {
    Refused,
    StoredPinOnly,
    Reconstruct,
}

/// Rule — Reconstruct an absent Workspace pin only from the original Launch lineage.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures launch_lineage_rule(original, retained, predecessor, result)))]
pub fn launch_lineage(
    original: (&str, u64),
    retained: Option<(&str, u64)>,
    predecessor: Option<(&str, u64)>,
) -> LaunchLineage {
    if let Some((id, fence)) = retained {
        if predecessor.is_some() && id == original.0 && fence == original.1 {
            LaunchLineage::Reconstruct
        } else {
            LaunchLineage::Refused
        }
    } else if matches!(predecessor, Some((id, fence)) if id == original.0 && fence == original.1) {
        LaunchLineage::Reconstruct
    } else {
        LaunchLineage::StoredPinOnly
    }
}

/// Rule — Keep a stored Workspace only at its own profile index and either exact historical ID.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures launch_workspace_pin_rule(saved, expected_index, current_id, historical_id, valid)))]
pub fn launch_workspace_pin_matches(
    saved: (u16, &str),
    expected_index: u16,
    current_id: &str,
    historical_id: &str,
) -> bool {
    saved.0 == expected_index && (saved.1 == current_id || saved.1 == historical_id)
}

/// Rule — A saved reservation list must cover exactly the requested additional profiles.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures launch_workspace_count_rule(stored, requested, valid)))]
pub fn launch_workspace_count_matches(stored: Option<usize>, requested: usize) -> bool {
    match stored {
        Some(count) => count == requested,
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LaunchWorkspaceAction {
    Default,
    Profile(u16),
}

/// Rule — Derive the default Launch key at zero and the indexed profile key everywhere else.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures launch_workspace_action_rule(index, action)))]
pub fn launch_workspace_action(index: u16) -> LaunchWorkspaceAction {
    match index {
        0 => LaunchWorkspaceAction::Default,
        index => LaunchWorkspaceAction::Profile(index),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LaunchPinSource<'a, Row, Reference> {
    Stored(&'a Row),
    Reconstruct(&'a Reference),
    Refused,
}

/// Rule — Reuse the stored default pin or read the first profile only under reconstruction custody.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures launch_default_pin_rule(lineage, stored, first, source)))]
pub fn launch_default_pin<'a, Row, Reference>(
    lineage: LaunchLineage,
    stored: Option<&'a Row>,
    first: Option<&'a Reference>,
) -> LaunchPinSource<'a, Row, Reference> {
    match (lineage, stored, first) {
        (LaunchLineage::Refused, _, _) => LaunchPinSource::Refused,
        (_, Some(pin), _) => LaunchPinSource::Stored(pin),
        (LaunchLineage::Reconstruct, None, Some(reference)) => {
            LaunchPinSource::Reconstruct(reference)
        }
        _ => LaunchPinSource::Refused,
    }
}
