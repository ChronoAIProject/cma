//! Process-local counts of the conditional writes issued by operation workers.

use crate::agent_ownership::acquisition_ops::{
    classify_acquisition_cas, statement_observation, AcquisitionCasOutcome,
};
use mongodb::error::Error;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("work_telemetry_spec.rs");

const CAS_ATTEMPTS_TOTAL: &str = "cma_lifecycle_cas_attempts_total";

#[derive(Clone, Copy)]
pub enum CasWorker {
    Sandbox,
    Workspace,
    Agent,
    Outbox,
    Ownership,
    Reconciliation,
}

impl CasWorker {
    // formal: no decision — Project the worker tag to its distinct metric label.
    fn label(self) -> &'static str {
        match self {
            Self::Sandbox => "sandbox",
            Self::Workspace => "workspace",
            Self::Agent => "agent",
            Self::Outbox => "outbox",
            Self::Ownership => "ownership",
            Self::Reconciliation => "reconciliation",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CasOutcome {
    Applied,
    WriteConflict,
    StaleFence,
    Superseded,
    Unknown,
    Other,
}

impl CasOutcome {
    // formal: no decision — Project the outcome tag to its distinct metric label.
    fn label(self) -> &'static str {
        match self {
            Self::Applied => "applied",
            Self::WriteConflict => "write_conflict",
            Self::StaleFence => "stale_fence",
            Self::Superseded => "superseded",
            Self::Unknown => "unknown",
            Self::Other => "other",
        }
    }

    // formal: core — Classify the exact driver statement observation with the shared CAS rule. | agent_ownership::acquisition_ops::classify_acquisition_cas
    pub fn from_mongo(error: &Error) -> Self {
        cas_acquisition_outcome(classify_acquisition_cas(statement_observation(error)))
    }
}

/// Rule — A conditional-write metric keeps the exact acquisition outcome tag.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cas_acquisition_outcome_result(outcome, result)))]
pub fn cas_acquisition_outcome(outcome: AcquisitionCasOutcome) -> CasOutcome {
    match outcome {
        AcquisitionCasOutcome::Applied => CasOutcome::Applied,
        AcquisitionCasOutcome::StaleFence => CasOutcome::StaleFence,
        AcquisitionCasOutcome::WriteConflict => CasOutcome::WriteConflict,
        AcquisitionCasOutcome::Unknown => CasOutcome::Unknown,
        AcquisitionCasOutcome::Other => CasOutcome::Other,
    }
}

// formal: no decision — Describe the conditional-write counter on the existing metric route.
pub fn describe_cas_counter() {
    metrics::describe_counter!(
        CAS_ATTEMPTS_TOTAL,
        "Actual conditional write attempts by worker and outcome"
    );
}

/// Count once at the actual conditional write boundary, including each issued retry.
// formal: no decision — Increment once with the supplied worker and outcome labels.
pub fn record_cas(worker: CasWorker, outcome: CasOutcome) {
    metrics::counter!(CAS_ATTEMPTS_TOTAL, "worker" => worker.label(), "outcome" => outcome.label())
        .increment(1);
}
