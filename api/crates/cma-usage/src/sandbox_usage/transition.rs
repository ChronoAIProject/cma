//! Decide lifecycle usage and project its state and event on plain data.

use super::{
    Allocation, HomeObservation, Observation, SandboxId, SandboxUsage, SubjectId, UsageError,
    UsageEvent, UsageEventKind, UsageTotals,
};
use crate::usage_amount;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures super::observation_allocation_rule(sandbox, &result)))]
pub fn allocation_for_observation(sandbox: &Observation<'_>) -> Allocation {
    allocation_from_status(
        sandbox.status.as_str(),
        sandbox.has_runtime,
        sandbox.cpu_millis,
        sandbox.memory_mib,
        sandbox.home,
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures super::observation_input_rule(sandbox, source_seq, observed, &result)))]
pub fn observation_input<'a>(
    sandbox: &Observation<'a>,
    source_seq: u64,
    observed: u64,
) -> ObservationInput<'a> {
    ObservationInput {
        sandbox_id: sandbox.id,
        owner: sandbox.owner,
        name: sandbox.name,
        status: sandbox.status.as_str(),
        allocation: allocation_for_observation(sandbox),
        source_seq,
        source_revision: sandbox.revision,
        observed,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures super::stopped_allocation_rule(&allocation, &result)))]
pub fn without_compute(allocation: Allocation) -> Allocation {
    Allocation {
        running: false,
        cpu_millis: 0,
        memory_mib: 0,
        ..allocation
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures super::status_allocation_rule(status, has_runtime, cpu_millis, memory_mib, home, &result)))]
pub fn allocation_from_status(
    status: &str,
    has_runtime: bool,
    cpu_millis: u32,
    memory_mib: u32,
    home: Option<HomeObservation>,
) -> Allocation {
    usage_amount::observed_allocation(
        compute_stopped(status),
        has_runtime,
        cpu_millis,
        memory_mib,
        home,
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures super::stopped_status_rule(status, result)))]
pub fn compute_stopped(status: &str) -> bool {
    status == "failed" || status == "retired"
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures super::usage_observation_rule(previous, input, created_at, checkpoint, include_zero, result)))]
pub fn observe_at(
    previous: Option<&SandboxUsage>,
    input: &ObservationInput<'_>,
    created_at: u64,
    checkpoint: bool,
    include_zero: bool,
) -> Result<Option<(SandboxUsage, UsageEvent)>, UsageError> {
    let Some(previous) = previous else {
        return Ok(Some(first_observation(input, created_at)?));
    };
    match plan_observation(previous, input, checkpoint, include_zero)? {
        Some(plan) => Ok(Some(apply_observation(previous, input, plan))),
        None => Ok(None),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures super::first_observation_rule(input, created_at, result)))]
pub fn first_observation(
    input: &ObservationInput<'_>,
    created_at: u64,
) -> Result<(SandboxUsage, UsageEvent), UsageError> {
    if input.observed < created_at {
        return Err(UsageError::InvalidTime);
    }
    let complete = input.source_seq == 1 && input.observed == created_at;
    let status = input.status.to_owned();
    let zero = UsageTotals {
        uptime_seconds: 0,
        cpu_millis_seconds: 0,
        memory_mib_seconds: 0,
        disk_gib_seconds: 0,
    };
    let state = SandboxUsage {
        sandbox_id: input.sandbox_id.clone(),
        owner: input.owner.clone(),
        name: input.name.to_owned(),
        status: status.clone(),
        allocation: input.allocation.clone(),
        created_at,
        tracking_started_at: input.observed,
        last_observed_at: input.observed,
        source_seq: input.source_seq,
        source_revision: input.source_revision,
        revision: 1,
        has_started: input.allocation.running,
        complete_lifecycle: complete,
        totals: zero.clone(),
    };
    let event = UsageEvent {
        sandbox_id: input.sandbox_id.clone(),
        owner: input.owner.clone(),
        revision: 1,
        source_seq: input.source_seq,
        kind: if complete {
            UsageEventKind::Created
        } else {
            UsageEventKind::Baseline
        },
        started_at: input.observed,
        ended_at: input.observed,
        allocation: Allocation {
            running: false,
            cpu_millis: 0,
            memory_mib: 0,
            disk_gib: 0,
        },
        next_allocation: input.allocation.clone(),
        status,
        quantity: zero,
    };
    Ok((state, event))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures super::applied_observation_rule(previous, input, plan, result.0, result.1)))]
pub fn apply_observation(
    previous: &SandboxUsage,
    input: &ObservationInput<'_>,
    plan: ObservationPlan,
) -> (SandboxUsage, UsageEvent) {
    let status = input.status.to_owned();
    let event = UsageEvent {
        sandbox_id: input.sandbox_id.clone(),
        owner: input.owner.clone(),
        revision: plan.revision,
        source_seq: input.source_seq,
        kind: plan.kind,
        started_at: previous.last_observed_at,
        ended_at: plan.ended_at,
        allocation: plan.previous_allocation,
        next_allocation: plan.allocation.clone(),
        status: status.clone(),
        quantity: plan.quantity,
    };
    let state = SandboxUsage {
        sandbox_id: previous.sandbox_id.clone(),
        owner: previous.owner.clone(),
        name: input.name.to_owned(),
        status,
        allocation: plan.allocation,
        created_at: previous.created_at,
        tracking_started_at: previous.tracking_started_at,
        last_observed_at: plan.ended_at,
        source_seq: input.source_seq,
        source_revision: input.source_revision,
        revision: plan.revision,
        has_started: previous.has_started || event.next_allocation.running,
        complete_lifecycle: previous.complete_lifecycle,
        totals: plan.totals,
    };
    (state, event)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ObservationInput<'a> {
    pub sandbox_id: &'a SandboxId,
    pub owner: &'a SubjectId,
    pub name: &'a str,
    pub status: &'a str,
    pub allocation: Allocation,
    pub source_seq: u64,
    pub source_revision: u64,
    pub observed: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ObservationPlan {
    pub previous_allocation: Allocation,
    pub allocation: Allocation,
    pub ended_at: u64,
    pub kind: UsageEventKind,
    pub quantity: UsageTotals,
    pub revision: u64,
    pub totals: UsageTotals,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures super::observation_plan_rule(previous, input, checkpoint, include_zero, result)))]
pub fn plan_observation(
    previous: &SandboxUsage,
    input: &ObservationInput<'_>,
    checkpoint: bool,
    include_zero: bool,
) -> Result<Option<ObservationPlan>, UsageError> {
    if previous.sandbox_id != *input.sandbox_id
        || previous.owner != *input.owner
        || input.source_seq < previous.source_seq
        || input.source_revision < previous.source_revision
    {
        return Err(UsageError::Conflict);
    }
    let allocation = retirement_allocation(previous, input.status, &input.allocation);
    let previous_allocation = previous.current_allocation();
    let same_label =
        previous.status.as_str() == input.status && previous.name.as_str() == input.name;
    let unchanged = equivalent_allocation(&previous.allocation, &allocation) && same_label;
    let terminal_correction = !equivalent_allocation(&previous_allocation, &previous.allocation)
        && equivalent_allocation(&previous_allocation, &allocation)
        && same_label;
    let source_advanced = input.source_seq != previous.source_seq
        || input.source_revision != previous.source_revision;
    if !source_advanced && !unchanged && !terminal_correction {
        return Err(UsageError::Conflict);
    }
    let ended_at = input.observed.max(previous.last_observed_at);
    if unchanged
        && !source_advanced
        && (!checkpoint
            || ended_at == previous.last_observed_at
            || (!include_zero && empty_allocation(&previous.allocation)))
    {
        return Ok(None);
    }
    let kind = select_event(previous, input.name, input.status, &allocation);
    let quantity = previous_allocation.usage(ended_at - previous.last_observed_at)?;
    let revision = previous
        .revision
        .checked_add(1)
        .ok_or(UsageError::Overflow)?;
    let totals = previous.totals.checked_add(&quantity)?;
    Ok(Some(ObservationPlan {
        previous_allocation,
        allocation,
        ended_at,
        kind,
        quantity,
        revision,
        totals,
    }))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures super::equivalent_allocation_rule(left, right, result)))]
pub fn equivalent_allocation(left: &Allocation, right: &Allocation) -> bool {
    left.running == right.running
        && left.cpu_millis == right.cpu_millis
        && left.memory_mib == right.memory_mib
        && left.disk_gib == right.disk_gib
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures super::empty_allocation_rule(allocation, result)))]
pub fn empty_allocation(allocation: &Allocation) -> bool {
    !allocation.running
        && allocation.cpu_millis == 0
        && allocation.memory_mib == 0
        && allocation.disk_gib == 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures super::retirement_allocation_rule(previous, status, proposed, &result)))]
pub fn retirement_allocation(
    previous: &SandboxUsage,
    status: &str,
    proposed: &Allocation,
) -> Allocation {
    // Retirement cannot restart compute that terminal failure already stopped.
    if status == "retiring"
        && (compute_stopped(previous.status.as_str())
            || (previous.status.as_str() == "retiring" && !previous.allocation.running))
    {
        without_compute(proposed.clone())
    } else {
        proposed.clone()
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures super::select_event_rule(previous, name, status, allocation, result)))]
pub fn select_event(
    previous: &SandboxUsage,
    name: &str,
    status: &str,
    allocation: &Allocation,
) -> UsageEventKind {
    if status == "retired" {
        UsageEventKind::Terminated
    } else if previous.allocation.running && !allocation.running {
        if status == "pausing" || status == "paused" {
            UsageEventKind::Paused
        } else {
            UsageEventKind::Terminated
        }
    } else if !previous.allocation.running && allocation.running {
        if previous.has_started {
            UsageEventKind::Resumed
        } else {
            UsageEventKind::Started
        }
    } else if !equivalent_allocation(&previous.allocation, allocation) {
        UsageEventKind::ResourcesChanged
    } else if previous.name.as_str() == name && previous.status.as_str() == status {
        UsageEventKind::Checkpoint
    } else {
        UsageEventKind::StateChanged
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures super::baseline_anchor_rule(previous, observed, result)))]
pub fn baseline_anchor(previous: &SandboxUsage, observed: u64) -> SandboxUsage {
    let mut anchor = previous.clone();
    anchor.last_observed_at = observed.max(previous.last_observed_at);
    anchor
}

#[cfg_attr(verus_keep_ghost, verus_spec(ensures super::baseline_tags_rule(old(state), final(state), old(event), final(event))))]
pub fn mark_baseline(state: &mut SandboxUsage, event: &mut UsageEvent) {
    state.complete_lifecycle = false;
    event.kind = UsageEventKind::Baseline;
}
