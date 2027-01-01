//! Adapt Sandbox lifecycle records to the usage ledger.

use crate::sandbox::Sandbox;
use cma_usage::sandbox_usage::{self as usage, Observation};

pub use cma_usage::sandbox_usage::{
    timestamp, Allocation, SandboxUsage, UsageError, UsageEvent, UsageEventKind, UsageTotals,
};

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
