//! Authority for isolating or releasing a staged workspace checkout.

use crate::enforcement::exact_bytes;

#[cfg(verus_keep_ghost)]
include!("discard_spec.rs");

/// The operation names the directory. Its complete request digest identifies the admitted work.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures staging_key_rule(saved, expected, result)))]
pub fn staging_key(saved: (&[u8], &[u8]), expected: (&[u8], &[u8])) -> bool {
    exact_bytes(saved.0, expected.0) && exact_bytes(saved.1, expected.1)
}

/// The durable checkout marker. Old intent-only records have no stored inode.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscardState {
    Unmarked,
    Legacy,
    Pending((u64, u64)),
    Isolated((u64, u64)),
    Absent,
}

/// Old isolated records can omit source_name. A recorded name binds the complete source path digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_isolation_rule(state, inode, fingerprint_size, admitted, intent, marker, source, result)))]
pub fn legacy_isolation(
    state: DiscardState,
    inode: (u64, u64),
    fingerprint_size: usize,
    admitted: (&[u8], &[u8]),
    intent: (&[u8], &[u8]),
    marker: (&[u8], &[u8]),
    source: Option<(&[u8], &[u8])>,
) -> bool {
    let DiscardState::Isolated(saved) = state else {
        return false;
    };
    fingerprint_size == 32
        && saved.0 == inode.0
        && saved.1 == inode.1
        && staging_key(intent, admitted)
        && staging_key(marker, admitted)
        && match source {
            Some((computed, recorded)) => exact_bytes(computed, recorded),
            None => true,
        }
}

/// A probe is a prerequisite, never permission to skip the setup writer guard.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JoinDecision {
    RequireJoin,
    NoWriter,
    VerifyCheckout((u64, u64)),
    VerifyLegacyTrash((u64, u64)),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StageObservation {
    pub identity: (u64, u64),
    pub cloned: bool,
    pub setup_running: bool,
}

/// The marker selects which observation matters. A durable pending record owns its own inode.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures discard_join_rule(state, checkpoint, present, setup_started, tracks_setup, empty, result)))]
pub fn discard_join(
    state: DiscardState,
    checkpoint: Option<StageObservation>,
    present: bool,
    setup_started: bool,
    tracks_setup: bool,
    empty: bool,
) -> JoinDecision {
    match state {
        DiscardState::Unmarked => {
            if setup_started {
                return JoinDecision::RequireJoin;
            }
            match checkpoint {
                Some(stage) => {
                    if stage.cloned && !stage.setup_running {
                        JoinDecision::VerifyCheckout(stage.identity)
                    } else {
                        JoinDecision::RequireJoin
                    }
                }
                None => {
                    if tracks_setup || empty {
                        JoinDecision::NoWriter
                    } else {
                        JoinDecision::RequireJoin
                    }
                }
            }
        }
        DiscardState::Legacy => match checkpoint {
            Some(stage) if !present => JoinDecision::VerifyLegacyTrash(stage.identity),
            _ => JoinDecision::RequireJoin,
        },
        DiscardState::Pending(id) => {
            if present {
                JoinDecision::VerifyCheckout(id)
            } else {
                JoinDecision::NoWriter
            }
        }
        DiscardState::Isolated(_) | DiscardState::Absent => {
            if present {
                JoinDecision::RequireJoin
            } else {
                JoinDecision::NoWriter
            }
        }
    }
}

/// A completed marker cannot authorize a second removal, even for the same inode.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiscardPlan {
    Reappeared,
    Release((u64, u64)),
    Complete,
    Resume((u64, u64)),
    MissingIdentity,
    VerifyLegacy((u64, u64)),
    Start,
    MissingEvidence,
    MarkAbsent,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures discard_plan_rule(state, present, checkpoint, result)))]
pub fn discard_plan(
    state: DiscardState,
    present: bool,
    checkpoint: Option<(u64, u64)>,
) -> DiscardPlan {
    match (state, present) {
        (DiscardState::Isolated(_), true) | (DiscardState::Absent, true) => DiscardPlan::Reappeared,
        (DiscardState::Isolated(id), false) => DiscardPlan::Release(id),
        (DiscardState::Absent, false) => DiscardPlan::Complete,
        (DiscardState::Pending(id), _) => DiscardPlan::Resume(id),
        (DiscardState::Legacy, _) => match checkpoint {
            None => DiscardPlan::MissingIdentity,
            Some(id) => {
                if present {
                    DiscardPlan::Start
                } else {
                    DiscardPlan::VerifyLegacy(id)
                }
            }
        },
        (DiscardState::Unmarked, true) => DiscardPlan::Start,
        (DiscardState::Unmarked, false) => {
            if checkpoint.is_some() {
                DiscardPlan::MissingEvidence
            } else {
                DiscardPlan::MarkAbsent
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preparation {
    IdentityConflict,
    ReadSetupMarker,
    ClearUnrecorded,
    Verify(Option<(u64, u64)>),
}

/// None means unobserved. Never clear a checkout when a writer may already have started.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures discard_preflight_rule(state, checkpoint, started, tracking, empty, result)))]
pub fn discard_preflight(
    state: DiscardState,
    checkpoint: Option<(u64, u64)>,
    started: Option<bool>,
    tracking: bool,
    empty: bool,
) -> Preparation {
    match state {
        DiscardState::Pending(id) | DiscardState::Isolated(id) => {
            if let Some(saved) = checkpoint {
                if saved.0 != id.0 || saved.1 != id.1 {
                    return Preparation::IdentityConflict;
                }
            }
            Preparation::Verify(Some(id))
        }
        DiscardState::Unmarked if checkpoint.is_none() => match started {
            None => Preparation::ReadSetupMarker,
            Some(false) if tracking || empty => Preparation::ClearUnrecorded,
            _ => Preparation::Verify(None),
        },
        _ => Preparation::Verify(checkpoint),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Absence {
    Consistent,
    ReadSetupMarker,
    Conflict,
}

/// Only the absence marker and the unmarked case need a fresh setup observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures discard_absence_rule(state, checkpoint, present, started, result)))]
pub fn discard_absence(
    state: DiscardState,
    checkpoint: bool,
    present: bool,
    started: Option<bool>,
) -> Absence {
    if present {
        return Absence::Consistent;
    }
    match state {
        DiscardState::Absent if checkpoint => Absence::Conflict,
        DiscardState::Absent | DiscardState::Unmarked => match started {
            None => Absence::ReadSetupMarker,
            Some(true) => Absence::Conflict,
            Some(false) => Absence::Consistent,
        },
        _ => Absence::Consistent,
    }
}

/// The lock is empty for its whole lifetime. The serialized owner record has a 4 KiB ceiling.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum WriterFile {
    Lock,
    Record,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures writer_file_rule(kind, regular, size, result)))]
pub fn writer_file(kind: WriterFile, regular: bool, size: u64) -> bool {
    regular
        && match kind {
            WriterFile::Lock => size == 0,
            WriterFile::Record => size <= 4096,
        }
}

/// A supervisor may replace a boot at startup. An existing writer can only be checked.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RemovalWriter<'a> {
    pub sandbox: &'a [u8],
    pub home: &'a [u8],
    pub generation: u64,
    pub boot: &'a [u8],
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures writer_claim_rule(saved, next, result)))]
pub fn writer_claim(saved: Option<RemovalWriter>, next: RemovalWriter) -> bool {
    match saved {
        None => true,
        Some(old) => {
            old.generation <= next.generation
                && exact_bytes(old.sandbox, next.sandbox)
                && exact_bytes(old.home, next.home)
        }
    }
}

/// A shared reader and an exclusive finalizer both need a published, exact boot identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures writer_guard_rule(saved, current, result)))]
pub fn writer_guard(saved: Option<RemovalWriter>, current: RemovalWriter) -> bool {
    let owner = match saved {
        Some(published) => published,
        None => return false,
    };
    writer_claim(Some(owner), current)
        && owner.generation == current.generation
        && exact_bytes(owner.boot, current.boot)
}

/// A foreign slot is ignored by name. An owned slot in the wrong directory invalidates the scan.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures slot_binding_rule(saved, request, result)))]
pub fn slot_binding(saved: (&[u8], &[u8]), request: (&[u8], &[u8])) -> Option<bool> {
    if !exact_bytes(saved.0, request.0) {
        return Some(false);
    }
    if exact_bytes(saved.1, request.1) {
        Some(true)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemovalScope {
    CheckLiveName,
    ReplayPredecessor,
}

/// The live name can be reused. Only a previously started operation can finish against its predecessor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_scope_rule(successor, started, result)))]
pub fn removal_scope(successor: bool, started: bool) -> Option<RemovalScope> {
    if successor {
        if started {
            Some(RemovalScope::ReplayPredecessor)
        } else {
            None
        }
    } else {
        Some(RemovalScope::CheckLiveName)
    }
}

/// Check a live or dormant process against the durable binding, its path and the removal request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures visible_child_rule(binding, inside, requested, scope, result)))]
pub fn visible_child(
    binding: Option<bool>,
    inside: bool,
    requested: bool,
    scope: RemovalScope,
) -> bool {
    match binding {
        Some(true) => inside && requested,
        Some(false) => !requested && (!inside || matches!(scope, RemovalScope::ReplayPredecessor)),
        None => !inside && !requested,
    }
}

/// One projection for each requested slot and each durable binding, including inactive slots.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct InventoryRow {
    pub binding: Option<bool>,
    pub requested: bool,
    pub absent: bool,
}

/// Absence can explain a missing requested slot. It cannot cancel a conflicting durable owner.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inventory_complete_rule(rows@, result)))]
pub fn inventory_complete(rows: &[InventoryRow]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows@.len(),
            forall|i:int| 0 <= i < index ==> inventory_row_valid(#[trigger] rows@[i]),
        decreases rows@.len() - index,
    ))]
    while index < rows.len() {
        let row = rows[index];
        let admitted = match row.binding {
            Some(owned) => owned == row.requested,
            None => !row.requested || row.absent,
        };
        if !admitted {
            return false;
        }
        index += 1;
    }
    true
}

/// Pair sorted request slots with the unique admitted inventory. Zip alone loses a trailing slot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_inventory_rule(request_count, pending_count, pairs@, result)))]
pub fn removal_inventory(
    request_count: usize,
    pending_count: usize,
    pairs: &[(&[u8], &[u8])],
) -> bool {
    if request_count != pending_count || pairs.len() != request_count {
        return false;
    }
    let mut position = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant position <= pairs@.len(),
            forall|i:int| 0 <= i < position ==> same_bytes(#[trigger] pairs@[i].0@, pairs@[i].1@),
        decreases pairs@.len() - position,
    ))]
    while position < pairs.len() {
        let pair = pairs[position];
        if !exact_bytes(pair.0, pair.1) {
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(!same_bytes(pairs@[position as int].0@, pairs@[position as int].1@));
                assert(exists|i: int| 0 <= i < pairs@.len()
                    && !same_bytes(#[trigger] pairs@[i].0@, pairs@[i].1@));
            }
            return false;
        }
        position += 1;
    }
    true
}

/// A slot can be consumed once through durable absence or a stop for this exact operation and slot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stop_evidence_rule(expected, outstanding, stopped, result)))]
pub fn stop_evidence(
    expected: (&[u8], &[u8]),
    outstanding: bool,
    stopped: Option<(&[u8], &[u8], u32)>,
) -> bool {
    if !outstanding {
        return false;
    }
    match stopped {
        None => true,
        Some((operation, slot, live)) => {
            live == 0 && exact_bytes(operation, expected.0) && exact_bytes(slot, expected.1)
        }
    }
}

/// The publication point is reachable only after the last outstanding slot is consumed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures children_joined_rule(outstanding, result)))]
pub fn children_joined(outstanding: usize) -> bool {
    outstanding == 0
}

/// The encoded destination device may be historical. Authorize only the current home device and owned inode.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trash_identity_rule(expected, directory, observed, result)))]
pub fn trash_identity(expected: (u64, u64), directory: bool, observed: (u64, u64)) -> bool {
    directory && observed.0 == expected.0 && observed.1 == expected.1
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures session_root_rule(pid, saved, start, session, group, state, result)))]
pub fn session_root(
    pid: i32,
    saved: u64,
    start: u64,
    session: i32,
    group: i32,
    state: char,
) -> bool {
    start == saved && session == pid && group == pid && state != 'Z' && state != 'X'
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures session_member_rule(start, root, result)))]
pub fn session_member(start: u64, root: Option<u64>) -> bool {
    match root {
        Some(born) => start >= born,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures writer_descendant_rule(pid, start, parent, session, result)))]
pub fn writer_descendant(pid: i32, start: u64, parent: Option<u64>, session: Option<u64>) -> bool {
    pid > 1 && (session_member(start, parent) || session_member(start, session))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures setup_exempt_rule(state, current, ancestor, sibling, snapshot, result)))]
pub fn setup_exempt(
    state: char,
    current: (i32, u64),
    ancestor: Option<i32>,
    sibling: Option<i32>,
    snapshot: Option<(i32, u64)>,
) -> bool {
    if state == 'Z' || state == 'X' || ancestor == Some(current.0) || sibling == Some(current.0) {
        return true;
    }
    match snapshot {
        None => false,
        Some(saved) => saved.0 == current.0 && saved.1 == current.1,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checkout_site_rule(index, observed, expected, result)))]
pub fn checkout_site(index: usize, observed: &[u8], expected: &[u8]) -> Option<bool> {
    if exact_bytes(observed, expected) {
        Some(true)
    } else if index == 0 {
        Some(false)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures isolation_source_rule(historical, source, name, workspace_id, result)))]
pub fn isolation_source(
    historical: bool,
    source: Option<&[&[u8]]>,
    name: &[u8],
    workspace_id: &[u8],
) -> bool {
    let parts = match source {
        Some(parts) => parts,
        None => return !historical,
    };
    if parts.len() == 1 {
        return exact_bytes(parts[0], name);
    }
    historical
        && parts.len() == 3
        && exact_bytes(parts[0], b".cma")
        && (exact_bytes(parts[1], b"preparing") || exact_bytes(parts[1], b"removing"))
        && exact_bytes(parts[2], workspace_id)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures isolation_key_rule(saved, requested, result)))]
pub fn isolation_key(saved: (&[u8], &[u8], &[u8]), requested: (&[u8], &[u8], &[u8])) -> bool {
    let same_workspace = exact_bytes(saved.1, requested.1);
    same_workspace && exact_bytes(saved.0, requested.0) && exact_bytes(saved.2, requested.2)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures marker_shape_rule(regular, size, result)))]
pub fn marker_shape(regular: bool, size: u64) -> bool {
    regular && size <= 64
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trash_digest_rule(expected, actual, result)))]
pub fn trash_digest(expected: &[u8], actual: &[u8]) -> bool {
    expected.len() == 64 && exact_bytes(expected, actual)
}
