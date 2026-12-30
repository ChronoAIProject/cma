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
