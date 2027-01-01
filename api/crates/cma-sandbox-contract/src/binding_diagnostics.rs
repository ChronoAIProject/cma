//! Fixed, identity-free stage and outcome vocabulary for bounded binding attempts.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("binding_diagnostics_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum Stage {
    DurableRead,
    Adoption,
    NativeIdentity,
    NativeReadiness,
    NativeAssignment,
    TransportWait,
    Status,
    FinalLossObservation,
    InterruptionObservation,
    Transaction,
}

impl Stage {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_stage_name(self, result)))]
    pub fn name(self) -> &'static str {
        match self {
            Self::DurableRead => "durable_read",
            Self::Adoption => "adoption",
            Self::NativeIdentity => "native_identity",
            Self::NativeReadiness => "native_readiness",
            Self::NativeAssignment => "native_assignment",
            Self::TransportWait => "transport_wait",
            Self::Status => "status",
            Self::FinalLossObservation => "final_loss_observation",
            Self::InterruptionObservation => "interruption_observation",
            Self::Transaction => "transaction",
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum Outcome {
    Complete,
    Absent,
    Refused,
    Unavailable,
    Capacity,
    Conflict,
    Corrupt,
    Superseded,
    NotEligible,
    RecoveryScheduled,
    Failed,
    Deadline,
    Cancelled,
}

impl Outcome {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_outcome_name(self, result)))]
    pub fn name(self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::Absent => "absent",
            Self::Refused => "refused",
            Self::Unavailable => "unavailable",
            Self::Capacity => "capacity",
            Self::Conflict => "conflict",
            Self::Corrupt => "corrupt",
            Self::Superseded => "superseded",
            Self::NotEligible => "not_eligible",
            Self::RecoveryScheduled => "recovery_scheduled",
            Self::Failed => "failed",
            Self::Deadline => "deadline",
            Self::Cancelled => "cancelled",
        }
    }
}

#[cfg(not(verus_keep_ghost))]
mod scope;
#[cfg(not(verus_keep_ghost))]
pub use scope::{adapter, adapter_outcome, measure, scope};

// Rule — An incomplete timing reports deadline only at or after its originally scoped deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_timing_outcome_rule(deadline_elapsed, result)))]
pub fn binding_timing_outcome(deadline_elapsed: bool) -> Outcome {
    if deadline_elapsed {
        Outcome::Deadline
    } else {
        Outcome::Cancelled
    }
}
