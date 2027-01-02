//! Allocation metering at the durable Sandbox lifecycle boundary.
//!
//! CPU and memory accrue while a nonterminal Sandbox has a runtime bound.
//! A retained home accrues storage even while its runtime is paused or failed.
//! These are allocated resource-time quantities, not sampled CPU utilization,
//! RSS or filesystem bytes used.

pub mod minute_checkpoint;

use serde::{Deserialize, Serialize};

use cma_sandbox_domain::status::SandboxStatus;

use cma_types::{SandboxId, SubjectId};

use crate::{range::Range, seconds_from_rfc3339, usage_amount};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sandbox_usage_spec.rs");

pub(crate) mod transition;
#[cfg(verus_keep_ghost)]
include!("sandbox_usage_exports_spec.rs");

pub use crate::usage_amount::{Allocation, HomeObservation, UsageError, UsageTotals};

/// Recorded lifecycle inputs needed by allocation metering.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Observation<'a> {
    pub id: &'a SandboxId,
    pub owner: &'a SubjectId,
    pub name: &'a str,
    pub status: SandboxStatus,
    pub created_at: &'a str,
    pub revision: u64,
    pub has_runtime: bool,
    pub cpu_millis: u32,
    pub memory_mib: u32,
    pub home: Option<HomeObservation>,
}

impl Allocation {
    // formal: core — Convert the caller's Into<Observation> input before applying the verified observation allocation rule. | sandbox_usage::transition::allocation_for_observation
    pub fn from_sandbox<'a>(sandbox: impl Into<Observation<'a>>) -> Self {
        transition::allocation_for_observation(&sandbox.into())
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageEventKind {
    Created,
    Started,
    Paused,
    Resumed,
    Terminated,
    ResourcesChanged,
    StateChanged,
    Checkpoint,
    /// Existing Sandbox: only observations from this point are accounted.
    Baseline,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct SandboxUsage {
    pub sandbox_id: SandboxId,
    pub owner: SubjectId,
    pub name: String,
    pub status: String,
    pub allocation: Allocation,
    pub created_at: u64,
    pub tracking_started_at: u64,
    pub last_observed_at: u64,
    pub source_seq: u64,
    pub source_revision: u64,
    pub revision: u64,
    pub has_started: bool,
    pub complete_lifecycle: bool,
    pub totals: UsageTotals,
}

impl SandboxUsage {
    /// Legacy terminal rows can retain compute allocation until the next checkpoint.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures current_allocation_rule(self, &result)))]
    pub fn current_allocation(&self) -> Allocation {
        if transition::compute_stopped(self.status.as_str()) {
            transition::without_compute(self.allocation.clone())
        } else {
            self.allocation.clone()
        }
    }

    /// A live tail is projected at read time; reads never advance the ledger.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures totals_at_rule(self, as_of, result)))]
    pub fn totals_at(&self, as_of: u64) -> Result<UsageTotals, UsageError> {
        self.totals.checked_add(
            &self.current_allocation().usage(
                as_of
                    .checked_sub(self.last_observed_at)
                    .ok_or(UsageError::InvalidTime)?,
            )?,
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageSummary {
    pub sandbox_count: u64,
    pub running_count: u64,
    pub incomplete_lifecycle_count: u64,
    pub tracking_started_at: Option<u64>,
    pub totals: UsageTotals,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageEvent {
    pub sandbox_id: SandboxId,
    pub owner: SubjectId,
    pub revision: u64,
    pub source_seq: u64,
    pub kind: UsageEventKind,
    pub started_at: u64,
    pub ended_at: u64,
    /// Allocation during [started_at, ended_at), before the transition.
    pub allocation: Allocation,
    pub next_allocation: Allocation,
    pub status: String,
    pub quantity: UsageTotals,
}

impl UsageEvent {
    // formal: no decision — Format the Sandbox ID and ledger revision.
    pub fn transaction_id(&self) -> String {
        format!("cma-usage:{}:{}", self.sandbox_id, self.revision)
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures event_within_rule(self, from, to, result)))]
    pub fn within(&self, from: u64, to: u64) -> Result<UsageTotals, UsageError> {
        usage_amount::usage_within(
            &self.allocation,
            Range {
                from: self.started_at,
                to: self.ended_at,
            },
            Range { from, to },
        )
    }
}

/// Pure lifecycle middleware. Persistence commits the returned state and event
/// in the same transaction as the source lifecycle change. A periodic checkpoint
/// closes a stable billing interval without modifying the Sandbox itself.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures standard_observation_rule(previous, sandbox, source_seq, at, checkpoint, result)))]
pub fn observe(
    previous: Option<&SandboxUsage>,
    sandbox: &Observation<'_>,
    source_seq: u64,
    at: &str,
    checkpoint: bool,
) -> Result<Option<(SandboxUsage, UsageEvent)>, UsageError> {
    observe_inner(previous, sandbox, source_seq, at, checkpoint, false)
}

/// Close observed zero-allocation time only while a funded window needs proof.
/// Callers must use an actual observation time, never a projected future cutoff.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funded_checkpoint_rule(previous, sandbox, source_seq, at, result)))]
pub fn observe_funded_checkpoint(
    previous: Option<&SandboxUsage>,
    sandbox: &Observation<'_>,
    source_seq: u64,
    at: &str,
) -> Result<Option<(SandboxUsage, UsageEvent)>, UsageError> {
    observe_inner(previous, sandbox, source_seq, at, true, true)
}

/// Retained evidence includes observed zero allocation for every owner.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capture_checkpoint_rule(previous, sandbox, source_seq, at, result)))]
pub fn observe_capture_checkpoint(
    previous: Option<&SandboxUsage>,
    sandbox: &Observation<'_>,
    source_seq: u64,
    at: &str,
) -> Result<Option<(SandboxUsage, UsageEvent)>, UsageError> {
    observe_inner(previous, sandbox, source_seq, at, true, true)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observation_adapter_rule(previous, sandbox, source_seq, at, checkpoint, include_zero, result)))]
fn observe_inner(
    previous: Option<&SandboxUsage>,
    sandbox: &Observation<'_>,
    source_seq: u64,
    at: &str,
    checkpoint: bool,
    include_zero: bool,
) -> Result<Option<(SandboxUsage, UsageEvent)>, UsageError> {
    let observed = timestamp(at)?;
    let created_at = timestamp(sandbox.created_at)?;
    let input = transition::observation_input(sandbox, source_seq, observed);
    transition::observe_at(previous, &input, created_at, checkpoint, include_zero)
}

/// An older writer changed the aggregate without advancing its usage ledger.
/// Preserve confirmed totals, exclude the uncertain tail and resume coverage.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    usage_rebaseline_contract(previous, sandbox, source_seq, at, result)
))]
pub fn rebaseline(
    previous: &SandboxUsage,
    sandbox: &Observation<'_>,
    source_seq: u64,
    at: &str,
) -> Result<Option<(SandboxUsage, UsageEvent)>, UsageError> {
    let at_seconds = timestamp(at)?;
    let anchor = transition::baseline_anchor(previous, at_seconds);
    let observed = observe(Some(&anchor), sandbox, source_seq, at, true);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! { let ghost before_tags = observed; }
    let result = match observed {
        Ok(Some((mut state, mut event))) => {
            transition::mark_baseline(&mut state, &mut event);
            Ok(Some((state, event)))
        }
        unchanged => unchanged,
    };
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(rebaseline_result_rule(before_tags, result));
        assert(exists |wall: u64, input: SandboxUsage, outcome: Result<Option<(SandboxUsage, UsageEvent)>, UsageError>|
            #![trigger usage_timestamp_rule(at, Ok(wall)), baseline_anchor_rule(previous, wall, input),
                standard_observation_rule(Some(&input), sandbox, source_seq, at, true, outcome)]
            usage_timestamp_rule(at, Ok(wall))
            && baseline_anchor_rule(previous, wall, input)
            && standard_observation_rule(Some(&input), sandbox, source_seq, at, true, outcome)
            && rebaseline_result_rule(outcome, result));
    }
    result
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures usage_timestamp_rule(value, result)))]
pub fn timestamp(value: &str) -> Result<u64, UsageError> {
    match seconds_from_rfc3339(value) {
        Some(seconds) if seconds > 0 => Ok(seconds),
        _ => Err(UsageError::InvalidTime),
    }
}
