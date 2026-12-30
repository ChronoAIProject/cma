//! Adapt Sandbox lifecycle records to the usage ledger.

use crate::sandbox::Sandbox;
use cma_usage::sandbox_usage::{self as usage, HomeObservation, Observation};

pub use cma_usage::sandbox_usage::{
    timestamp, Allocation, SandboxUsage, UsageError, UsageEvent, UsageEventKind, UsageTotals,
};

impl<'a> From<&'a Sandbox> for Observation<'a> {
    // formal: open — Prove the lifecycle and resource fields, including the optional home receipt, release flag and capacity.
    fn from(sandbox: &'a Sandbox) -> Self {
        Self {
            id: &sandbox.id,
            owner: &sandbox.owner,
            name: &sandbox.name,
            status: sandbox.status,
            created_at: &sandbox.created_at,
            revision: sandbox.revision,
            has_runtime: sandbox.runtime.is_some(),
            cpu_millis: sandbox.profile.content.cpu_millis,
            memory_mib: sandbox.profile.content.memory_mib,
            home: sandbox.lifecycle.home.as_ref().map(|home| HomeObservation {
                has_receipt: home.receipt.is_some(),
                released: home.released,
                capacity_gib: home.request.policy.capacity_gib,
            }),
        }
    }
}

// formal: open — Project a Sandbox observation using the usage ledger.
pub fn observe(
    previous: Option<&SandboxUsage>,
    sandbox: &Sandbox,
    source_seq: u64,
    at: &str,
    checkpoint: bool,
) -> Result<Option<(SandboxUsage, UsageEvent)>, UsageError> {
    usage::observe(
        previous,
        &Observation::from(sandbox),
        source_seq,
        at,
        checkpoint,
    )
}

// formal: open — Close zero-allocation time from a funded observation.
pub fn observe_funded_checkpoint(
    previous: Option<&SandboxUsage>,
    sandbox: &Sandbox,
    source_seq: u64,
    at: &str,
) -> Result<Option<(SandboxUsage, UsageEvent)>, UsageError> {
    usage::observe_funded_checkpoint(previous, &Observation::from(sandbox), source_seq, at)
}

// formal: open — Close zero-allocation time from a capture observation.
pub fn observe_capture_checkpoint(
    previous: Option<&SandboxUsage>,
    sandbox: &Sandbox,
    source_seq: u64,
    at: &str,
) -> Result<Option<(SandboxUsage, UsageEvent)>, UsageError> {
    usage::observe_capture_checkpoint(previous, &Observation::from(sandbox), source_seq, at)
}

// formal: open — Preserve confirmed usage and resume observation after a legacy write.
pub fn rebaseline(
    previous: &SandboxUsage,
    sandbox: &Sandbox,
    source_seq: u64,
    at: &str,
) -> Result<Option<(SandboxUsage, UsageEvent)>, UsageError> {
    usage::rebaseline(previous, &Observation::from(sandbox), source_seq, at)
}
