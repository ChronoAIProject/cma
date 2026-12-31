use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("funding_phase_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
pub enum Effect {
    /// The model gateway proved the charge and all preceding effects.
    Finished { spent: u64 },
    /// The model gateway proved that no work or charge started.
    NotStarted,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
pub enum PhaseState {
    Reserved,
    InFlight,
    Settled(Effect),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DispatchReadback {
    Current,
    CheckpointChanged,
    ReconciliationRequired,
}

// Rule — A dispatch read must recover the exact reservation before considering its phase.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures dispatch_readback_rule(identity_matches, digest_matches, state, result)))]
pub fn dispatch_readback(
    identity_matches: bool,
    digest_matches: bool,
    state: &PhaseState,
) -> DispatchReadback {
    if !identity_matches || !digest_matches {
        DispatchReadback::CheckpointChanged
    } else if matches!(state, PhaseState::InFlight) {
        DispatchReadback::ReconciliationRequired
    } else {
        DispatchReadback::Current
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum FailedDispatchPlan {
    CheckpointChanged,
    SettleReservedAsNotStarted,
    ReturnSettled(Effect),
    ReconciliationRequired,
}

// Rule — A failed dispatch may settle only an exact Reserved hold as NotStarted.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures failed_dispatch_plan_rule(exact, state, limit, result)))]
pub fn failed_dispatch_plan(exact: bool, state: &PhaseState, limit: u64) -> FailedDispatchPlan {
    if !exact {
        return FailedDispatchPlan::CheckpointChanged;
    }
    match *state {
        PhaseState::Reserved => FailedDispatchPlan::SettleReservedAsNotStarted,
        PhaseState::Settled(Effect::Finished { spent }) if spent > limit => {
            FailedDispatchPlan::ReconciliationRequired
        }
        PhaseState::Settled(effect) => FailedDispatchPlan::ReturnSettled(effect),
        PhaseState::InFlight => FailedDispatchPlan::ReconciliationRequired,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum FundingReconciliation {
    CheckpointChanged,
    ObserveGateway,
    SettleReservedAsNotStarted,
    Retain,
}

// Rule — An exact terminal command may release a Reserved hold while InFlight always requires the gateway.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_reconciliation_rule(exact, terminal, state, result)))]
pub fn funding_reconciliation(
    exact: bool,
    terminal: bool,
    state: &PhaseState,
) -> FundingReconciliation {
    if !exact {
        return FundingReconciliation::CheckpointChanged;
    }
    match state {
        PhaseState::InFlight => FundingReconciliation::ObserveGateway,
        PhaseState::Reserved if terminal => FundingReconciliation::SettleReservedAsNotStarted,
        _ => FundingReconciliation::Retain,
    }
}

// Rule — Accept an authority readback only for the same reservation, a newer version, and the exact requested state and charge.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checkpoint_advance_rule(exact, before_version, observed_version, requested, observed, result)))]
pub fn checkpoint_advanced(
    exact: bool,
    before_version: u64,
    observed_version: u64,
    requested: &PhaseState,
    observed: &PhaseState,
) -> bool {
    if !exact || before_version >= observed_version {
        return false;
    }
    match (requested, observed) {
        (PhaseState::Reserved, PhaseState::Reserved)
        | (PhaseState::InFlight, PhaseState::InFlight)
        | (PhaseState::Settled(Effect::NotStarted), PhaseState::Settled(Effect::NotStarted)) => {
            true
        }
        (
            PhaseState::Settled(Effect::Finished { spent: expected }),
            PhaseState::Settled(Effect::Finished { spent }),
        ) => *expected == *spent,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FundingClaimRoute {
    NoFundingNeeded,
    FundingUnavailable,
    RequireFundedMessage,
}

// Rule — Only a required, funded message may proceed with an admitted funding identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_claim_route_rule(required, message, configured, result)))]
pub fn funding_claim_route(required: bool, message: bool, configured: bool) -> FundingClaimRoute {
    if !required || !message {
        FundingClaimRoute::NoFundingNeeded
    } else if !configured {
        FundingClaimRoute::FundingUnavailable
    } else {
        FundingClaimRoute::RequireFundedMessage
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct FundingDispatchTarget {
    pub runtime_generation: u64,
    pub operation_sequence: u64,
}

// Rule — A funded dispatch can use only the exact runtime generation and the same dispatch-fenced operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funded_dispatch_binding_rule(&expected, generation, operation, result)))]
pub fn current_funded_dispatch(
    expected: FundingDispatchTarget,
    generation: Option<u64>,
    operation: Option<(u64, bool)>,
) -> bool {
    match (generation, operation) {
        (Some(generation), Some((sequence, fenced))) => {
            generation == expected.runtime_generation
                && sequence == expected.operation_sequence
                && fenced
        }
        _ => false,
    }
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for Effect { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for Effect { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for PhaseState { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for PhaseState { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
