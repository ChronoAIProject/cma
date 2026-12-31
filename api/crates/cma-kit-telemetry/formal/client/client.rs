use cma_kit_telemetry::{
    sample_registration, sample_registration_rule, select_unix_elapsed, unix_elapsed_rule,
    worker::{
        completion_counter, completion_gauge, counts_as_success, phase_success_rule, worker_gauge_rule, worker_gauge_write, GaugeEvent,
        GaugeUpdate,
    },
};
use vstd::prelude::*;

verus! {
pub fn check_unix_elapsed(elapsed: Option<(u64, u32)>) {
    let selected = select_unix_elapsed(elapsed, (0, 0));
    let ghost expected = if elapsed.is_some() { elapsed->Some_0 } else { (0u64, 0u32) };
    assert(selected == expected); // checks unix_elapsed_rule with check_unix_elapsed in sampling_records_fractional_unix_time

    assert(unix_elapsed_rule(None, (0u64, 0u32), (0u64, 0u32)));
    assert(!unix_elapsed_rule(None, (0u64, 0u32), (0u64, 1u32)));
    assert(unix_elapsed_rule(Some((0u64, 0u32)), (0u64, 1u32), (0u64, 0u32)));
    assert(unix_elapsed_rule(Some((0u64, 1u32)), (0u64, 0u32), (0u64, 1u32)));
    assert(!unix_elapsed_rule(Some((0u64, 1u32)), (0u64, 0u32), (0u64, 0u32)));
    assert(unix_elapsed_rule(
        Some((u64::MAX, 999_999_999u32)), (0u64, 0u32), (u64::MAX, 999_999_999u32)
    ));
    assert(!unix_elapsed_rule(
        Some((u64::MAX, 999_999_999u32)), (0u64, 0u32), (u64::MAX, 999_999_998u32)
    ));
}

pub fn check_sample_registration() {
    let (name, target, module) = sample_registration();
    let ghost original_module = match module {
        Some(path) => path@ == "cma::telemetry"@,
        None => false,
    };
    assert(name@ == "cma_telemetry_sample_timestamp_seconds"@ && target@ == "cma::telemetry"@ && original_module); // checks sample_registration_rule with check_sample_registration in sampling::sample_registers_and_sets_once_on_each_active_recorder

    proof {
        reveal_strlit("cma_telemetry_sample_timestamp_seconds");
        reveal_strlit("cma_telemetry_sample_timestamp_millis");
        reveal_strlit("cma::telemetry");
        reveal_strlit("cma::telemetry::worker");
    }
    let ghost name = "cma_telemetry_sample_timestamp_seconds";
    let ghost target = "cma::telemetry";
    assert(sample_registration_rule((name, target, Some(target))));
    assert(!sample_registration_rule(("cma_telemetry_sample_timestamp_millis", target, Some(target))));
    assert(!sample_registration_rule((name, "cma::telemetry::worker", Some(target))));
    assert(!sample_registration_rule((name, target, None)));
    assert(!sample_registration_rule((name, target, Some("cma::telemetry::worker"))));
}

pub fn check_phase_success(outcome: &str) {
    let actual = counts_as_success(outcome);
    assert(actual == (outcome@ =~= "ok"@ || outcome@ =~= "idle"@ || outcome@ =~= "attempted"@)); // checks phase_success_rule with check_phase_success in completion_counts_every_outcome_and_only_success_updates_phase

    proof {
        reveal_strlit("");
        reveal_strlit("OK");
        reveal_strlit("ok");
        reveal_strlit("idle ");
        reveal_strlit("idle");
        reveal_strlit("attempt");
        reveal_strlit("attempted");
    }
    assert(phase_success_rule("ok"));
    assert(phase_success_rule("idle"));
    assert(phase_success_rule("attempted"));
    assert(!phase_success_rule(""));
    assert(!phase_success_rule("OK"));
    assert(!phase_success_rule("idle "));
    assert(!phase_success_rule("attempt"));
}

pub fn check_worker_gauge(event: GaugeEvent, worker: &'static str) {
    let (metric, key, value, update) = worker_gauge_write(event, worker);
    let ghost agrees = match event {
        GaugeEvent::Start => metric@ == "cma_worker_alive"@ && update == GaugeUpdate::Increment(1),
        GaugeEvent::Heartbeat => metric@ == "cma_worker_heartbeat_timestamp_seconds"@
            && update == GaugeUpdate::Timestamp,
        GaugeEvent::Queued(queued) => metric@ == "cma_worker_local_queued"@
            && update == GaugeUpdate::Set(queued),
        GaugeEvent::Active(active) => metric@ == "cma_worker_local_active"@
            && update == GaugeUpdate::Set(active),
        GaugeEvent::Stop => metric@ == "cma_worker_alive"@ && update == GaugeUpdate::Decrement(1),
        GaugeEvent::ClearQueued => metric@ == "cma_worker_local_queued"@ && update == GaugeUpdate::Set(0),
        GaugeEvent::ClearActive => metric@ == "cma_worker_local_active"@ && update == GaugeUpdate::Set(0),
    };
    assert(key@ == "worker"@ && value@ == worker@ && agrees); // checks worker_gauge_rule with check_worker_gauge in worker_shutdown_clears_queue_and_keeps_heartbeat

    proof {
        reveal_strlit("  MiXeD  ");
        reveal_strlit("MiXeD");
    }
    assert(worker_gauge_rule(GaugeEvent::Start, "", ("cma_worker_alive", "worker", "", GaugeUpdate::Increment(1))));
    assert(worker_gauge_rule(GaugeEvent::Heartbeat, "", ("cma_worker_heartbeat_timestamp_seconds", "worker", "", GaugeUpdate::Timestamp)));
    assert(worker_gauge_rule(GaugeEvent::Queued(0), "  MiXeD  ", ("cma_worker_local_queued", "worker", "  MiXeD  ", GaugeUpdate::Set(0))));
    assert(worker_gauge_rule(GaugeEvent::Active(usize::MAX), "  MiXeD  ", ("cma_worker_local_active", "worker", "  MiXeD  ", GaugeUpdate::Set(usize::MAX))));
    assert(worker_gauge_rule(GaugeEvent::Stop, "x", ("cma_worker_alive", "worker", "x", GaugeUpdate::Decrement(1))));
    assert(worker_gauge_rule(GaugeEvent::ClearQueued, "x", ("cma_worker_local_queued", "worker", "x", GaugeUpdate::Set(0))));
    assert(worker_gauge_rule(GaugeEvent::ClearActive, "x", ("cma_worker_local_active", "worker", "x", GaugeUpdate::Set(0))));
    assert(!worker_gauge_rule(GaugeEvent::Heartbeat, "", ("cma_worker_heartbeat_timestamp_seconds", "worker", "", GaugeUpdate::Set(0))));
    assert(!worker_gauge_rule(GaugeEvent::Queued(0), "  MiXeD  ", ("cma_worker_local_queued", "worker", "MiXeD", GaugeUpdate::Set(0))));
    assert(!worker_gauge_rule(GaugeEvent::Active(usize::MAX), "x", ("cma_worker_local_active", "worker", "x", GaugeUpdate::Set((usize::MAX - 1) as usize))));
    assert(!worker_gauge_rule(GaugeEvent::Stop, "x", ("cma_worker_alive", "worker", "x", GaugeUpdate::Increment(1))));
}

pub fn check_completion_counter(worker: &'static str, phase: &'static str, outcome: &'static str) {
    let ((name, labels), amount) = completion_counter(worker, phase, outcome);
    let ghost exact_labels = labels@[0].0@ == "worker"@ && labels@[0].1@ == worker@
        && labels@[1].0@ == "phase"@ && labels@[1].1@ == phase@
        && labels@[2].0@ == "outcome"@ && labels@[2].1@ == outcome@;
    assert(name@ == "cma_worker_operations_total"@ && amount == 1 && exact_labels); // checks completion_counter_rule with check_completion_counter in worker_observations_preserve_distinct_labels
}

pub fn check_completion_gauge(worker: &'static str, phase: &'static str, outcome: &'static str) {
    let selected = completion_gauge(worker, phase, outcome);
    let ghost exact = match selected {
        Some((name, labels)) => name@ == "cma_worker_phase_success_timestamp_seconds"@
            && labels@[0].0@ == "worker"@ && labels@[0].1@ == worker@
            && labels@[1].0@ == "phase"@ && labels@[1].1@ == phase@,
        None => false,
    };
    let ghost success = outcome@ == "idle"@ || outcome@ == "attempted"@ || outcome@ == "ok"@;
    assert(if success { exact } else { selected.is_none() }); // checks completion_gauge_rule with check_completion_gauge in completion_counts_every_outcome_and_only_success_updates_phase
}
}

use cma_kit_telemetry::{
    background_labels, scope_inputs, scoped_context,
    worker::{
        initial_observation, worker_drop_plan, worker_initialization, worker_queue_plan,
        worker_start_plan, InitialWrite,
    },
};

verus! {
pub fn check_worker_start(worker: &'static str) {
    let (writes, name) = worker_start_plan(worker);
    assert(name@ == worker@ && writes@[0] == GaugeEvent::Start && writes@[1] == GaugeEvent::Heartbeat); // checks worker_start_rule with check_worker_start in worker_lifecycle::worker_start_unwinds_if_heartbeat_registration_panics
}

pub fn check_worker_queue(queued: usize, active: usize) {
    let writes = worker_queue_plan(queued, active);
    assert(writes@[0] == GaugeEvent::Queued(queued) && writes@[1] == GaugeEvent::Active(active)); // checks worker_queue_rule with check_worker_queue in worker_shutdown_clears_queue_and_keeps_heartbeat
}

pub fn check_worker_drop() {
    let writes = worker_drop_plan();
    assert(writes@[0] == GaugeEvent::Stop && writes@[1] == GaugeEvent::ClearQueued && writes@[2] == GaugeEvent::ClearActive); // checks worker_drop_rule with check_worker_drop in worker_lifecycle::worker_future_cancellation_clears_only_its_observations
}

pub fn check_scoped_context(value: u64) {
    let live = scoped_context::<u64, ()>(Ok(value));
    assert(live == Some(value));
    let missing = scoped_context::<u64, ()>(Err(()));
    assert(missing is None);
    let literal = scoped_context::<u64, ()>(Ok(17));
    assert(literal == Some(17)); // checks scoped_context_rule with check_scoped_context in diagnostic_labels::current_distinguishes_active_context_from_a_fresh_default
}

pub fn check_worker_initialization(worker: &'static str) {
    let (label, metrics) = worker_initialization(worker);
    assert(label@ == worker@);
    assert(metrics@[2].1 is Counter && metrics@[2].2 is None);
    let (example, series) = worker_initialization("observer");
    let ghost exact = example@ == "observer"@ && series@[0].0@ == "cma_worker_alive"@
        && series@[4].2->Some_0@ == "discovery"@ && series@[5].2->Some_0@ == "execution"@
        && series@[6].2->Some_0@ == "reconciliation"@;
    assert(exact); // checks worker_initialization_rule with check_worker_initialization in worker_initialization_records_supplied_workers_at_zero
}

pub fn check_initial_observation(name: &'static str, worker: &'static str, phase: &'static str) {
    let gauge = initial_observation(worker, (name, InitialWrite::Gauge, Some(phase)));
    assert(gauge.name@ == name@ && gauge.worker.0@ == "worker"@ && gauge.worker.1@ == worker@
        && (gauge.phase matches Some((key, value)) && key@ == "phase"@ && value@ == phase@)
        && gauge.write is Gauge);
    assert(gauge.value == 0); // checks initial_observation_rule with check_initial_observation in worker_initialization_records_supplied_workers_at_zero

    let counter = initial_observation("observer", ("restarts", InitialWrite::Counter, None));
    assert(counter.name@ == "restarts"@ && counter.worker.1@ == "observer"@
        && counter.phase.is_none() && counter.write is Counter);
}

pub fn check_background_labels() {
    let actual = background_labels("observer");
    let empty = background_labels("");
    assert(actual.worker@ == "observer"@ && actual.route@ == "none"@ && actual.request_hash@ == "none"@ && actual.phase@ == "unspecified"@ && empty.worker@ == ""@); // checks background_labels_rule with check_background_labels in diagnostic_labels::context_construction_preserves_labels_and_sharing
}

pub fn background_labels_keep_the_supplied_worker(worker: &'static str) {
    let actual = background_labels(worker);
    assert(actual.worker@ == worker@ && actual.route@ == "none"@ && actual.request_hash@ == "none"@ && actual.phase@ == "unspecified"@);
}

pub fn check_scope_inputs(route: u64, hash: u64, worker: &'static str, phase: &'static str, work: &[u8]) {
    let ((seen_route, seen_hash, seen_worker, seen_phase), seen_work) =
        scope_inputs((route, hash, worker, phase), work);
    assert(seen_route == route && seen_hash == hash && seen_worker == worker && seen_phase == phase && seen_work == work);
    let ((route, hash, worker, phase), called) = scope_inputs((7u32, 9u32, "worker", "phase"), false);
    assert(route == 7 && hash == 9 && worker@ == "worker"@ && phase@ == "phase"@ && !called); // checks scope_inputs_rule with check_scope_inputs in diagnostic_labels::scope_forwards_original_labels_and_work
}

}
