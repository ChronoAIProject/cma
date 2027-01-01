verus! {

pub open spec fn stopped_status_rule(status: &str, stopped: bool) -> bool {
    stopped <==> status@ == "failed"@ || status@ == "retired"@
}

pub open spec fn stopped_allocation_rule(prior: &Allocation, result: &Allocation) -> bool {
    !result.running && result.cpu_millis == 0 && result.memory_mib == 0 && result.disk_gib == prior.disk_gib
}

pub open spec fn status_allocation_rule(
    status: &str, runtime: bool, cpu: u32, memory: u32, home: Option<HomeObservation>, result: &Allocation,
) -> bool {
    usage_amount::observed_allocation_rule(stopped_status_rule(status, true), runtime, cpu, memory, home, result)
}

pub open spec fn current_allocation_rule(state: &SandboxUsage, result: &Allocation) -> bool {
    if state.status@ == "failed"@ || state.status@ == "retired"@ {
        stopped_allocation_rule(&state.allocation, result)
    } else {
        *result == state.allocation
    }
}

pub open spec fn totals_at_rule(state: &SandboxUsage, now: u64, result: Result<UsageTotals, UsageError>) -> bool {
    if now < state.last_observed_at {
        result == Err(UsageError::InvalidTime)
    } else {
        let seconds = (now - state.last_observed_at) as u64;
        exists|allocation: Allocation| #[trigger] current_allocation_rule(state, &allocation)
            && if let Some(tail) = usage_quantity(&allocation, seconds) {
                usage_amount::totals_add_rule(&state.totals, &tail, result)
            } else {
                result == Err(UsageError::Overflow)
            }
    }
}

pub open spec fn usage_quantity(allocation: &Allocation, seconds: u64) -> Option<UsageTotals> {
    let cpu = allocation.cpu_millis as int * seconds;
    let memory = allocation.memory_mib as int * seconds;
    let disk = allocation.disk_gib as int * seconds;
    if cpu > u64::MAX || memory > u64::MAX || disk > u64::MAX {
        None
    } else {
        Some(UsageTotals {
            uptime_seconds: if allocation.running { seconds } else { 0 },
            cpu_millis_seconds: cpu as u64, memory_mib_seconds: memory as u64, disk_gib_seconds: disk as u64,
        })
    }
}

pub open spec fn event_within_rule(event: &UsageEvent, from: u64, to: u64, result: Result<UsageTotals, UsageError>) -> bool {
    usage_amount::usage_within_rule(&event.allocation, Range { from: event.started_at, to: event.ended_at }, Range { from, to }, result)
}

pub open spec fn usage_timestamp_rule(value: &str, result: Result<u64, UsageError>) -> bool {
    match result {
        Ok(seconds) => seconds > 0 && cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(value@), Some(seconds)),
        Err(error) => error == UsageError::InvalidTime &&
            !(exists|seconds: u64| #[trigger] cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(value@), Some(seconds)) && seconds > 0),
    }
}

pub open spec fn equivalent_allocation_rule(left: &Allocation, right: &Allocation, result: bool) -> bool {
    result <==> *left == *right
}

pub open spec fn empty_allocation_rule(allocation: &Allocation, result: bool) -> bool {
    result <==> *allocation == Allocation { running: false, cpu_millis: 0, memory_mib: 0, disk_gib: 0 }
}

pub open spec fn retirement_allocation_rule(
    previous: &SandboxUsage, status: &str, proposed: &Allocation, result: &Allocation,
) -> bool {
    if status@ == "retiring"@ && (previous.status@ == "failed"@ || previous.status@ == "retired"@
        || (previous.status@ == "retiring"@ && !previous.allocation.running))
    {
        stopped_allocation_rule(proposed, result)
    } else {
        *result == *proposed
    }
}

pub open spec fn select_event_rule(
    previous: &SandboxUsage, name: &str, status: &str, allocation: &Allocation, result: UsageEventKind,
) -> bool {
    let retired = status@ == "retired"@;
    let paused = status@ == "pausing"@ || status@ == "paused"@;
    let running_before = previous.allocation.running;
    let running_after = allocation.running;
    let changed = previous.allocation != *allocation;
    let same_label = previous.name@ == name@ && previous.status@ == status@;
    &&& ((result == UsageEventKind::Terminated) <==> retired || (running_before && !running_after && !paused))
    &&& ((result == UsageEventKind::Paused) <==> !retired && running_before && !running_after && paused)
    &&& ((result == UsageEventKind::Resumed) <==> !retired && !running_before && running_after && previous.has_started)
    &&& ((result == UsageEventKind::Started) <==> !retired && !running_before && running_after && !previous.has_started)
    &&& ((result == UsageEventKind::ResourcesChanged) <==> !retired && running_before == running_after && changed)
    &&& ((result == UsageEventKind::Checkpoint) <==> !retired && !changed && same_label)
    &&& ((result == UsageEventKind::StateChanged) <==> !retired && !changed && !same_label)
    &&& result != UsageEventKind::Created && result != UsageEventKind::Baseline
}

pub open spec fn observation_plan_rule(
    previous: &SandboxUsage, input: &ObservationInput, checkpoint: bool, include_zero: bool,
    result: Result<Option<ObservationPlan>, UsageError>,
) -> bool {
    if previous.sandbox_id.0@ != input.sandbox_id.0@ || previous.owner.0@ != input.owner.0@
        || input.source_seq < previous.source_seq || input.source_revision < previous.source_revision
    {
        result == Err(UsageError::Conflict)
    } else {
        exists|previous_allocation: Allocation, allocation: Allocation|
            #[trigger] current_allocation_rule(previous, &previous_allocation)
            && #[trigger] retirement_allocation_rule(previous, input.status, &input.allocation, &allocation)
            && observation_from_allocations(previous, input, checkpoint, include_zero, previous_allocation, allocation, result)
    }
}

pub open spec fn observation_from_allocations(
    previous: &SandboxUsage, input: &ObservationInput, checkpoint: bool, include_zero: bool,
    previous_allocation: Allocation, allocation: Allocation, result: Result<Option<ObservationPlan>, UsageError>,
) -> bool {
    let same_label = previous.name@ == input.name@ && previous.status@ == input.status@;
    let unchanged = previous.allocation == allocation && same_label;
    let corrected = previous_allocation != previous.allocation && previous_allocation == allocation && same_label;
    let same_source = previous.source_seq == input.source_seq && previous.source_revision == input.source_revision;
    let ended = if input.observed > previous.last_observed_at { input.observed } else { previous.last_observed_at };
    let seconds = (ended - previous.last_observed_at) as u64;
    if same_source && !unchanged && !corrected {
        result == Err(UsageError::Conflict)
    } else if same_source && unchanged && (!checkpoint || seconds == 0
        || (!include_zero && empty_allocation_rule(&previous.allocation, true)))
    {
        result == Ok(None)
    } else if previous.revision == u64::MAX {
        result == Err(UsageError::Overflow)
    } else if let Some(quantity) = usage_quantity(&previous_allocation, seconds) {
        match result {
            Ok(Some(plan)) => plan.previous_allocation == previous_allocation && plan.allocation == allocation
                && plan.ended_at == ended && plan.quantity == quantity && plan.revision as int == previous.revision + 1
                && select_event_rule(previous, input.name, input.status, &plan.allocation, plan.kind)
                && usage_amount::totals_add_rule(&previous.totals, &quantity, Ok(plan.totals)),
            Err(UsageError::Overflow) => usage_amount::totals_add_rule(&previous.totals, &quantity, Err(UsageError::Overflow)),
            _ => false,
        }
    } else {
        result == Err(UsageError::Overflow)
    }
}

pub open spec fn first_observation_rule(
    input: &ObservationInput, created_at: u64, result: Result<(SandboxUsage, UsageEvent), UsageError>,
) -> bool {
    if created_at > input.observed {
        result == Err(UsageError::InvalidTime)
    } else {
        match result {
            Ok((state, event)) => {
                let from_birth = input.source_seq == 1 && input.observed == created_at;
                &&& state.sandbox_id == *input.sandbox_id && state.owner == *input.owner
                &&& state.name@ == input.name@ && state.status@ == input.status@
                &&& state.allocation == input.allocation && state.has_started == input.allocation.running
                &&& state.created_at == created_at && state.tracking_started_at == input.observed
                &&& state.last_observed_at == input.observed && state.revision == 1
                &&& state.source_seq == input.source_seq && state.source_revision == input.source_revision
                &&& state.complete_lifecycle == from_birth && zero_usage(state.totals)
                &&& event.sandbox_id == *input.sandbox_id && event.owner == *input.owner
                &&& event.status@ == input.status@ && event.revision == 1 && event.source_seq == input.source_seq
                &&& event.started_at == input.observed && event.ended_at == input.observed
                &&& event.kind == if from_birth { UsageEventKind::Created } else { UsageEventKind::Baseline }
                &&& empty_allocation_rule(&event.allocation, true)
                &&& zero_usage(event.quantity) && event.next_allocation == input.allocation
            },
            _ => false,
        }
    }
}

pub open spec fn zero_usage(quantity: UsageTotals) -> bool {
    quantity == UsageTotals {
        uptime_seconds: 0, cpu_millis_seconds: 0, memory_mib_seconds: 0, disk_gib_seconds: 0,
    }
}

pub open spec fn applied_observation_rule(
    previous: &SandboxUsage, input: &ObservationInput, plan: ObservationPlan, state: SandboxUsage, event: UsageEvent,
) -> bool {
    &&& state.sandbox_id == previous.sandbox_id && state.owner == previous.owner
    &&& state.name@ == input.name@ && state.status@ == input.status@
    &&& state.allocation == plan.allocation && state.has_started == (previous.has_started || plan.allocation.running)
    &&& state.created_at == previous.created_at && state.tracking_started_at == previous.tracking_started_at
    &&& state.last_observed_at == plan.ended_at && state.revision == plan.revision
    &&& state.source_seq == input.source_seq && state.source_revision == input.source_revision
    &&& state.complete_lifecycle == previous.complete_lifecycle && state.totals == plan.totals
    &&& event.sandbox_id == *input.sandbox_id && event.owner == *input.owner && event.status@ == input.status@
    &&& event.revision == plan.revision && event.source_seq == input.source_seq
    &&& event.started_at == previous.last_observed_at && event.ended_at == plan.ended_at
    &&& event.kind == plan.kind && event.allocation == plan.previous_allocation
    &&& event.next_allocation == plan.allocation && event.quantity == plan.quantity
}

pub open spec fn usage_observation_rule(
    previous: Option<&SandboxUsage>, input: &ObservationInput, created_at: u64, checkpoint: bool,
    include_zero: bool, result: Result<Option<(SandboxUsage, UsageEvent)>, UsageError>,
) -> bool {
    match previous {
        None => match result {
            Ok(Some((state, event))) => first_observation_rule(input, created_at, Ok((state, event))),
            Ok(None) => false,
            Err(error) => first_observation_rule(input, created_at, Err(error)),
        },
        Some(previous) => match result {
            Ok(Some((state, event))) => {
                let plan = ObservationPlan {
                    previous_allocation: event.allocation, allocation: state.allocation,
                    ended_at: event.ended_at, kind: event.kind, quantity: event.quantity,
                    revision: event.revision, totals: state.totals,
                };
                observation_plan_rule(previous, input, checkpoint, include_zero, Ok(Some(plan)))
                    && applied_observation_rule(previous, input, plan, state, event)
            },
            Ok(None) => observation_plan_rule(previous, input, checkpoint, include_zero, Ok(None)),
            Err(error) => observation_plan_rule(previous, input, checkpoint, include_zero, Err(error)),
        },
    }
}

pub open spec fn baseline_anchor_rule(previous: &SandboxUsage, observed: u64, result: SandboxUsage) -> bool {
    result == SandboxUsage {
        last_observed_at: if observed > previous.last_observed_at { observed } else { previous.last_observed_at },
        ..*previous
    }
}

pub open spec fn baseline_tags_rule(
    previous: &SandboxUsage, current: &SandboxUsage, event: &UsageEvent, updated: &UsageEvent,
) -> bool {
    &&& *current == SandboxUsage { complete_lifecycle: false, ..*previous }
    &&& *updated == UsageEvent { kind: UsageEventKind::Baseline, ..*event }
}


pub open spec fn rebaseline_result_rule(
    original: Result<Option<(SandboxUsage, UsageEvent)>, UsageError>,
    result: Result<Option<(SandboxUsage, UsageEvent)>, UsageError>,
) -> bool {
    match original {
        Ok(Some((before, event))) => result == Ok(Some((
            SandboxUsage { complete_lifecycle: false, ..before },
            UsageEvent { kind: UsageEventKind::Baseline, ..event },
        ))),
        unchanged => result == unchanged,
    }
}

pub open spec fn usage_rebaseline_contract(
    previous: &SandboxUsage, sandbox: &Observation, source_seq: u64, at: &str,
    result: Result<Option<(SandboxUsage, UsageEvent)>, UsageError>,
) -> bool {
    ||| usage_timestamp_rule(at, Err(UsageError::InvalidTime)) && result == Err(UsageError::InvalidTime)
    ||| exists |wall: u64, input: SandboxUsage, outcome: Result<Option<(SandboxUsage, UsageEvent)>, UsageError>|
        #![trigger usage_timestamp_rule(at, Ok(wall)), baseline_anchor_rule(previous, wall, input),
            standard_observation_rule(Some(&input), sandbox, source_seq, at, true, outcome)]
        usage_timestamp_rule(at, Ok(wall))
        && baseline_anchor_rule(previous, wall, input)
        && standard_observation_rule(Some(&input), sandbox, source_seq, at, true, outcome)
        && rebaseline_result_rule(outcome, result)
}

pub open spec fn observation_allocation_rule(sandbox: &Observation, allocation: &Allocation) -> bool {
    usage_amount::observed_allocation_rule(
        sandbox.status == SandboxStatus::Failed || sandbox.status == SandboxStatus::Retired,
        sandbox.has_runtime, sandbox.cpu_millis, sandbox.memory_mib, sandbox.home,
        allocation)
}

pub open spec fn observation_input_rule(
    sandbox: &Observation, seq: u64, observed: u64, input: &ObservationInput,
) -> bool {
    &&& input.sandbox_id == sandbox.id && input.owner == sandbox.owner
    &&& input.name@ == sandbox.name@
    &&& cma_sandbox_domain::status::sandbox_status_tag(sandbox.status, input.status)
    &&& input.source_seq == seq && input.source_revision == sandbox.revision
    &&& input.observed == observed
    &&& observation_allocation_rule(sandbox, &input.allocation)
}

pub open spec fn standard_observation_rule(
    previous: Option<&SandboxUsage>, sandbox: &Observation, seq: u64, at: &str,
    checkpoint: bool, result: Result<Option<(SandboxUsage, UsageEvent)>, UsageError>,
) -> bool {
    observation_adapter_rule(previous, sandbox, seq, at, checkpoint, false, result)
}

pub open spec fn evidence_checkpoint_rule(
    previous: Option<&SandboxUsage>, sandbox: &Observation, seq: u64, at: &str,
    result: Result<Option<(SandboxUsage, UsageEvent)>, UsageError>,
) -> bool {
    observation_adapter_rule(previous, sandbox, seq, at, true, true, result)
}

pub open spec fn funded_checkpoint_rule(
    previous: Option<&SandboxUsage>, sandbox: &Observation, seq: u64, at: &str,
    result: Result<Option<(SandboxUsage, UsageEvent)>, UsageError>,
) -> bool {
    evidence_checkpoint_rule(previous, sandbox, seq, at, result)
}

pub open spec fn capture_checkpoint_rule(
    previous: Option<&SandboxUsage>, sandbox: &Observation, seq: u64, at: &str,
    result: Result<Option<(SandboxUsage, UsageEvent)>, UsageError>,
) -> bool {
    evidence_checkpoint_rule(previous, sandbox, seq, at, result)
}

pub open spec fn observation_adapter_rule(
    previous: Option<&SandboxUsage>, sandbox: &Observation, seq: u64, at: &str,
    checkpoint: bool, include_zero: bool, result: Result<Option<(SandboxUsage, UsageEvent)>, UsageError>,
) -> bool {
    ||| usage_timestamp_rule(at, Err(UsageError::InvalidTime)) && result == Err(UsageError::InvalidTime)
    ||| exists|observed: u64| {
        &&& #[trigger] usage_timestamp_rule(at, Ok(observed))
        &&& (usage_timestamp_rule(sandbox.created_at, Err(UsageError::InvalidTime)) && result == Err(UsageError::InvalidTime)
            || exists|created: u64, input: ObservationInput|
                #![trigger usage_timestamp_rule(sandbox.created_at, Ok(created)),
                    observation_input_rule(sandbox, seq, observed, &input)]
                usage_timestamp_rule(sandbox.created_at, Ok(created))
                && observation_input_rule(sandbox, seq, observed, &input)
                && usage_observation_rule(previous, &input, created, checkpoint, include_zero, result))
    }
}

}

#[path = "sandbox_usage_review_client.rs"]
mod sandbox_usage_review_client;
