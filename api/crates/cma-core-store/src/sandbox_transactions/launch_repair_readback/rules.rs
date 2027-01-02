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
pub enum LaunchReservation {
    Refused,
    Retain,
    Renumber,
    Reserve,
}

/// Rule — A saved Workspace must match its pin. It keeps its ID only while the operation keys stay the same. Without a saved Workspace the profile is read again.
#[cfg_attr(verus_keep_ghost, verus_spec(reservation => ensures launch_repair_reservation_rule(saved_pin_matches, same_keys, reservation)))]
pub fn launch_reservation(saved_pin_matches: Option<bool>, same_keys: bool) -> LaunchReservation {
    match (saved_pin_matches, same_keys) {
        (None, _) => LaunchReservation::Reserve,
        (Some(false), _) => LaunchReservation::Refused,
        (Some(true), true) => LaunchReservation::Retain,
        (Some(true), false) => LaunchReservation::Renumber,
    }
}

/// Every ID that one additional Workspace may already have.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct LaunchReservedIds<'a> {
    pub index: u16,
    pub reserved: &'a str,
    pub prior: &'a str,
    pub prior_historical: &'a str,
    pub original: &'a str,
    pub original_historical: &'a str,
}

/// Rule — The occupied-row check covers the default Workspace first, then five IDs for every additional one, in profile order.
#[cfg_attr(verus_keep_ghost, verus_spec(ids => ensures launch_reserved_ids_rule(default, items@, ids@)))]
pub fn launch_reserved_ids<'a>(
    default: [&'a str; 3],
    items: &[LaunchReservedIds<'a>],
) -> Vec<&'a str> {
    let mut ids = Vec::new();
    ids.push(default[0]);
    ids.push(default[1]);
    ids.push(default[2]);
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= items.len(),
            ids@ =~= launch_reserved_ids_prefix(default, items@, index as nat),
        decreases items.len() - index,
    ))]
    while index < items.len() {
        let item = items[index];
        ids.push(item.reserved);
        ids.push(item.prior);
        ids.push(item.prior_historical);
        ids.push(item.original);
        ids.push(item.original_historical);
        index += 1;
    }
    ids
}

/// Rule — The occupied-row check covers every additional profile index in order and the default index last.
#[cfg_attr(verus_keep_ghost, verus_spec(indices => ensures launch_reserved_indices_rule(items@, indices@)))]
pub fn launch_reserved_indices(items: &[LaunchReservedIds<'_>]) -> Vec<i32> {
    let mut indices = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= items.len(),
            indices@.len() == index,
            forall |i: int| 0 <= i < index ==> #[trigger] indices@[i] == items@[i].index as i32,
        decreases items.len() - index,
    ))]
    while index < items.len() {
        indices.push(items[index].index as i32);
        index += 1;
    }
    indices.push(0);
    indices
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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchKeySource<L> {
    Predecessor(L),
    Original,
}

/// Rule — The stored reservations were derived from the operation before this one, else from the first admission.
#[cfg_attr(verus_keep_ghost, verus_spec(source => ensures launch_key_source_rule(predecessor, source)))]
pub fn launch_key_source<L>(predecessor: Option<L>) -> LaunchKeySource<L> {
    match predecessor {
        Some(lease) => LaunchKeySource::Predecessor(lease),
        None => LaunchKeySource::Original,
    }
}

/// Rule — A Workspace is reserved only under its own key and with the exact profile that the Sandbox references. The profile is judged after the key.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    requires pinned ==> crate::rules::answers_one_result_for(valid, profile, reference),
    ensures launch_profile_admitted_rule(pinned, profile, reference, valid, admitted)
))]
pub fn launch_profile_admitted<P, R>(
    pinned: bool,
    profile: P,
    reference: R,
    valid: impl FnOnce(P, R) -> bool,
) -> bool {
    pinned && valid(profile, reference)
}

/// Rule — Any row at a reserved identifier or index refuses the whole reservation.
#[cfg_attr(verus_keep_ghost, verus_spec(free => ensures launch_reservation_free_rule(occupied, free)))]
pub fn launch_reservation_free<R>(occupied: Option<R>) -> bool {
    occupied.is_none()
}
