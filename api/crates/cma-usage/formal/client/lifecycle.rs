use cma_types::{SandboxId, SubjectId};
use cma_usage::sandbox_usage::*;
use vstd::prelude::*;

verus! {

fn sample_ids() -> (result: (SandboxId, SubjectId)) {
    (SandboxId(String::new()), SubjectId(String::new()))
}

fn sample_state(id: SandboxId, owner: SubjectId) -> (state: SandboxUsage)
    ensures
        state.sandbox_id == id && state.owner == owner,
        state.last_observed_at == 20 && state.revision == 4,
        state.source_seq == 7 && state.source_revision == 3,
        state.status@.len() == 0 && state.name@.len() == 0,
        state.allocation == (Allocation { running: true, cpu_millis: 2, memory_mib: 3, disk_gib: 4 }),
        state.totals == (UsageTotals { uptime_seconds: 5, cpu_millis_seconds: 10, memory_mib_seconds: 15, disk_gib_seconds: 20 }),
        state.complete_lifecycle,
{
    SandboxUsage {
        sandbox_id: id, owner, name: String::new(), status: String::new(),
        allocation: Allocation { running: true, cpu_millis: 2, memory_mib: 3, disk_gib: 4 },
        created_at: 15, tracking_started_at: 15, last_observed_at: 20, source_seq: 7,
        source_revision: 3, revision: 4, has_started: true, complete_lifecycle: true,
        totals: UsageTotals { uptime_seconds: 5, cpu_millis_seconds: 10, memory_mib_seconds: 15, disk_gib_seconds: 20 },
    }
}

pub fn check_stopped_status() {
    let value = compute_stopped("failed");
    assert(value); // checks sandbox_usage::stopped_status_rule as stopped_usage_status with check_stopped_status in lifecycle_observations_keep_disk_and_stop_compute
}

pub fn check_stopped_allocation() {
    let value = without_compute(Allocation { running: true, cpu_millis: 2, memory_mib: 3, disk_gib: 4 });
    assert(!value.running && value.cpu_millis == 0 && value.memory_mib == 0 && value.disk_gib == 4); // checks sandbox_usage::stopped_allocation_rule as stopped_usage_allocation with check_stopped_allocation in lifecycle_observations_keep_disk_and_stop_compute
}

pub fn check_status_allocation() {
    let value = allocation_from_status("failed", true, 2, 3, Some(HomeObservation { has_receipt: true, released: false, capacity_gib: 4 }));
    assert(!value.running && value.disk_gib == 4); // checks sandbox_usage::status_allocation_rule as status_usage_allocation with check_status_allocation in lifecycle_observations_keep_disk_and_stop_compute
}

pub fn check_current_allocation() {
    let (id, owner) = sample_ids();
    let mut state = sample_state(id, owner);
    state.status = "retired".to_owned();
    let value = state.current_allocation();
    assert(!value.running && value.disk_gib == 4); // checks sandbox_usage::current_allocation_rule as current_usage_allocation with check_current_allocation in lifecycle_observations_keep_disk_and_stop_compute
}

pub fn check_project_totals() {
    let (id, owner) = sample_ids();
    let state = sample_state(id, owner);
    let result = state.totals_at(19);
    assert(result == Err(UsageError::InvalidTime)); // checks sandbox_usage::totals_at_rule as usage_totals_at with check_project_totals in lifecycle_observations_keep_disk_and_stop_compute
}

pub fn check_event_within() {
    let (id, owner) = sample_ids();
    let allocation = Allocation { running: true, cpu_millis: 2, memory_mib: 3, disk_gib: 4 };
    let event = UsageEvent {
        sandbox_id: id, owner, revision: 1, source_seq: 1, kind: UsageEventKind::Checkpoint,
        started_at: 10, ended_at: 20, allocation: allocation.clone(), next_allocation: allocation,
        status: String::new(), quantity: UsageTotals { uptime_seconds: 10, cpu_millis_seconds: 20, memory_mib_seconds: 30, disk_gib_seconds: 40 },
    };
    let result = event.within(16, 15);
    assert(result == Err(UsageError::InvalidTime)); // checks sandbox_usage::event_within_rule as lifecycle_event_within with check_event_within in lifecycle_observations_keep_disk_and_stop_compute
}

pub fn check_usage_timestamp(value: &str)
    requires cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(value@), Some(0)),
{
    let result = timestamp(value);
    assert(result == Err(UsageError::InvalidTime)); // checks sandbox_usage::usage_timestamp_rule as lifecycle_timestamp with check_usage_timestamp in usage_compatibility::billed_interval_preserves_quantity_and_stored_shape
}

pub fn check_equivalent_allocation() {
    let left = Allocation { running: false, cpu_millis: 0, memory_mib: 0, disk_gib: 4 };
    let right = Allocation { running: false, cpu_millis: 0, memory_mib: 0, disk_gib: 0 };
    let equal = equivalent_allocation(&left, &right);
    assert(!equal); // checks sandbox_usage::equivalent_allocation_rule as lifecycle_equivalent_allocation with check_equivalent_allocation in lifecycle_observations_keep_disk_and_stop_compute
}

pub fn check_empty_allocation() {
    let allocation = Allocation { running: false, cpu_millis: 0, memory_mib: 0, disk_gib: 4 };
    let empty = empty_allocation(&allocation);
    assert(!empty); // checks sandbox_usage::empty_allocation_rule as lifecycle_empty_allocation with check_empty_allocation in lifecycle_sequence_preserves_revision_quantity_and_event_projection
}

pub fn check_retirement() {
    let (id, owner) = sample_ids();
    let mut state = sample_state(id, owner);
    state.status = "failed".to_owned();
    let proposed = Allocation { running: true, cpu_millis: 20, memory_mib: 30, disk_gib: 40 };
    let actual = retirement_allocation(&state, "retiring", &proposed);
    assert(!actual.running && actual.disk_gib == 40); // checks sandbox_usage::retirement_allocation_rule as lifecycle_retirement with check_retirement in lifecycle_observations_keep_disk_and_stop_compute
}

pub fn check_event_kind() {
    let (id, owner) = sample_ids();
    let state = sample_state(id, owner);
    proof {
        reveal_strlit("");
        reveal_strlit("retired");
        reveal_strlit("renamed");
        assert(state.name@ =~= ""@);
        assert(state.status@ =~= ""@);
    }
    let renamed = select_event(&state, "renamed", "", &state.allocation);
    assert(renamed == UsageEventKind::StateChanged); // checks sandbox_usage::select_event_rule as lifecycle_event_kind with check_event_kind in lifecycle_sequence_preserves_revision_quantity_and_event_projection
    let same = select_event(&state, "", "", &state.allocation);
    assert(same == UsageEventKind::Checkpoint);
    let new_status = select_event(&state, "", "active", &state.allocation);
    assert(new_status == UsageEventKind::StateChanged);
    let proposed = Allocation { running: false, cpu_millis: 0, memory_mib: 0, disk_gib: 0 };
    let paused = select_event(&state, "renamed", "paused", &proposed);
    assert(paused == UsageEventKind::Paused);
}

pub fn check_observation_plan() {
    let (id, owner) = sample_ids();
    let state = sample_state(id.clone(), owner.clone());
    let input = ObservationInput {
        sandbox_id: &id, owner: &owner, name: "", status: "",
        allocation: Allocation { running: true, cpu_millis: 2, memory_mib: 3, disk_gib: 4 },
        source_seq: 6, source_revision: 3, observed: 21,
    };
    let result = plan_observation(&state, &input, false, false);
    assert(result == Err(UsageError::Conflict)); // checks sandbox_usage::observation_plan_rule as lifecycle_observation_plan with check_observation_plan in lifecycle_sequence_preserves_revision_quantity_and_event_projection
}

pub fn check_first_observation() {
    let (id, owner) = sample_ids();
    let input = ObservationInput {
        sandbox_id: &id, owner: &owner, name: "", status: "",
        allocation: Allocation { running: true, cpu_millis: 2, memory_mib: 3, disk_gib: 4 },
        source_seq: 1, source_revision: 3, observed: 21,
    };
    let result = first_observation(&input, 21);
    assert(result is Ok && result->Ok_0.1.kind == UsageEventKind::Created && result->Ok_0.0.source_revision == 3 && result->Ok_0.0.complete_lifecycle); // checks sandbox_usage::first_observation_rule as lifecycle_first_observation with check_first_observation in lifecycle_observations_keep_disk_and_stop_compute
}

pub fn check_apply_observation() {
    let (id, owner) = sample_ids();
    let state = sample_state(id.clone(), owner.clone());
    let input = ObservationInput {
        sandbox_id: &id, owner: &owner, name: "", status: "",
        allocation: Allocation { running: false, cpu_millis: 0, memory_mib: 0, disk_gib: 4 },
        source_seq: 9, source_revision: 8, observed: 23,
    };
    let plan = ObservationPlan {
        previous_allocation: state.allocation.clone(), allocation: input.allocation.clone(),
        ended_at: 23, kind: UsageEventKind::Paused,
        quantity: UsageTotals { uptime_seconds: 3, cpu_millis_seconds: 6, memory_mib_seconds: 9, disk_gib_seconds: 12 },
        revision: 5,
        totals: UsageTotals { uptime_seconds: 8, cpu_millis_seconds: 16, memory_mib_seconds: 24, disk_gib_seconds: 32 },
    };
    let (current, event) = apply_observation(&state, &input, plan);
    assert(event.started_at == 20 && event.ended_at == 23 && event.quantity.cpu_millis_seconds == 6 && current.totals.disk_gib_seconds == 32 && current.source_revision == 8); // checks sandbox_usage::applied_observation_rule as lifecycle_apply_observation with check_apply_observation in lifecycle_sequence_preserves_revision_quantity_and_event_projection
}

pub fn check_observation() {
    let (id, owner) = sample_ids();
    let input = ObservationInput {
        sandbox_id: &id, owner: &owner, name: "", status: "",
        allocation: Allocation { running: true, cpu_millis: 2, memory_mib: 3, disk_gib: 4 },
        source_seq: 1, source_revision: 3, observed: 21,
    };
    let result = observe_at(None, &input, 22, false, false);
    assert(result == Err(UsageError::InvalidTime)); // checks sandbox_usage::usage_observation_rule as lifecycle_observe_at with check_observation in lifecycle_sequence_preserves_revision_quantity_and_event_projection
}

pub fn check_baseline_anchor() {
    let (id, owner) = sample_ids();
    let state = sample_state(id, owner);
    let anchor = baseline_anchor(&state, 25);
    assert(anchor.last_observed_at == 25 && anchor.totals.disk_gib_seconds == 20 && anchor.revision == 4); // checks sandbox_usage::baseline_anchor_rule as lifecycle_baseline_anchor with check_baseline_anchor in lifecycle_sequence_preserves_revision_quantity_and_event_projection
}

pub fn check_baseline_tags() {
    let (id, owner) = sample_ids();
    let mut state = sample_state(id.clone(), owner.clone());
    let mut event = UsageEvent {
        sandbox_id: id, owner, revision: 3, source_seq: 5, kind: UsageEventKind::Checkpoint,
        started_at: 12, ended_at: 20, allocation: state.allocation.clone(), next_allocation: state.allocation.clone(),
        status: String::new(), quantity: state.totals.clone(),
    };
    mark_baseline(&mut state, &mut event);
    assert(!state.complete_lifecycle && event.kind == UsageEventKind::Baseline && event.revision == 3); // checks sandbox_usage::baseline_tags_rule as lifecycle_baseline_tags with check_baseline_tags in lifecycle_sequence_preserves_revision_quantity_and_event_projection
}


fn observed_sandbox<'a>(id: &'a SandboxId, owner: &'a SubjectId, birth: &'a str) -> (sandbox: Observation<'a>)
    ensures
        sandbox.id == id && sandbox.owner == owner && sandbox.created_at == birth,
        sandbox.status == cma_sandbox_domain::status::SandboxStatus::Active,
        sandbox.revision == 9 && sandbox.has_runtime,
        sandbox.cpu_millis == 2 && sandbox.memory_mib == 3,
        sandbox.home == Some(HomeObservation { has_receipt: true, released: false, capacity_gib: 4 }),
        sandbox.name@ == "sample"@,
{
    Observation {
        id, owner, name: "sample", status: cma_sandbox_domain::status::SandboxStatus::Active,
        created_at: birth, revision: 9, has_runtime: true, cpu_millis: 2, memory_mib: 3,
        home: Some(HomeObservation { has_receipt: true, released: false, capacity_gib: 4 }),
    }
}

pub fn check_observation_allocation() {
    let (id, owner) = sample_ids();
    let sandbox = observed_sandbox(&id, &owner, "");
    let actual = allocation_for_observation(&sandbox);
    assert(actual == Allocation { running: true, cpu_millis: 2, memory_mib: 3, disk_gib: 4 }); // checks sandbox_usage::observation_allocation_rule as lifecycle_input_allocation with check_observation_allocation in lifecycle_observations_keep_disk_and_stop_compute
}

pub fn check_observation_input() {
    let (id, owner) = sample_ids();
    let sandbox = observed_sandbox(&id, &owner, "");
    let actual = observation_input(&sandbox, 2, 20);
    assert(actual.source_seq == 2 && actual.source_revision == 9 && actual.observed == 20 && actual.sandbox_id == &id && actual.owner == &owner && actual.name@ == "sample"@ && actual.status@ == "active"@); // checks sandbox_usage::observation_input_rule as lifecycle_input_fields with check_observation_input in lifecycle_sequence_preserves_revision_quantity_and_event_projection
}

}
