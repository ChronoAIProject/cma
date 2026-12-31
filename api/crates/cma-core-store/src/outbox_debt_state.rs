//! Persisted compensation debt phase and retirement linkage.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outbox_debt_state_spec.rs");

#[allow(unused_imports)]
use serde::{Deserialize, Serialize};

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)
)]
pub enum GuardResolution {
    GuardClearedOnSuccess,
    RollbackActivated,
    DispatchNeverReserved {
        retirement: Option<RetireLink>,
    },
    TransferredTo {
        retirement: RetireLink,
        successor_key: String,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct RetireLink {
    pub op_id: String,
    pub fence: u64,
}

/// The persisted signed attempt and revision counters cannot advance past their exact ceiling.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures debt_counter_ceiling(attempts, claim_revision, r)))]
pub fn counters_exhausted(attempts: u64, claim_revision: Option<u64>) -> bool {
    attempts == i64::MAX as u64 || claim_revision == Some(i64::MAX as u64)
}

/// The four persisted outbox phases after BSON decoding.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DebtPhase {
    GuardPending,
    Pending,
    Settled,
    DeadLetter,
}

/// The obligation determines which stored guard and settlement evidence is valid.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DebtClass {
    MintGuard,
    PoolClaimCleanup,
    CredentialRevoke,
    Other,
}

/// The decoded facts needed after checking settlement's phase. Optional fields
/// have already been parsed so presence and malformed data are distinct.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DebtState<'a> {
    pub class: DebtClass,
    pub phase: DebtPhase,
    pub resolution: Option<&'a GuardResolution>,
    pub sandbox_origin: bool,
    pub has_source_guard: bool,
    pub has_reservation: bool,
    pub has_successor: bool,
    pub has_settlement: bool,
}

/// A settlement field can only be present on a settled debt.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures debt_settlement_phase(phase, has_settlement, r)))]
pub fn permits_settlement(phase: DebtPhase, has_settlement: bool) -> bool {
    !has_settlement || matches!(phase, DebtPhase::Settled)
}

/// Which phase and evidence combinations are valid for this obligation.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures debt_resolution_rule(&state, r)))]
pub fn permits_resolution(state: DebtState<'_>) -> bool {
    use DebtPhase::*;
    use GuardResolution::*;

    match state.class {
        DebtClass::MintGuard => {
            !state.has_source_guard
                && match (state.phase, state.resolution) {
                    (GuardPending, None) => !state.has_successor,
                    (Settled, Some(GuardClearedOnSuccess)) => {
                        state.has_reservation && !state.has_settlement
                    }
                    (Settled, Some(TransferredTo { .. })) => {
                        state.has_reservation && !state.has_successor && !state.has_settlement
                    }
                    (Settled, Some(DispatchNeverReserved { .. })) => {
                        !state.has_reservation && !state.has_successor && !state.has_settlement
                    }
                    (Pending | Settled | DeadLetter, Some(RollbackActivated)) => {
                        state.has_reservation && !state.has_successor
                    }
                    _ => false,
                }
        }
        DebtClass::PoolClaimCleanup => {
            state.sandbox_origin
                && !state.has_source_guard
                && state.resolution.is_none()
                && !state.has_reservation
                && !state.has_successor
                && (!matches!(state.phase, Settled) || state.has_settlement)
        }
        DebtClass::CredentialRevoke | DebtClass::Other => {
            !matches!(state.phase, GuardPending)
                && state.resolution.is_none()
                && !state.has_reservation
                && !state.has_successor
                && (!state.has_source_guard
                    || (matches!(state.class, DebtClass::CredentialRevoke) && state.sandbox_origin))
        }
    }
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for GuardResolution { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for GuardResolution { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for RetireLink { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for RetireLink { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
