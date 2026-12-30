use cma_sandbox_ops::reconciliation_telemetry_rules::*;
use cma_sandbox_ops::rules::Phase;
use vstd::prelude::*;

verus! {
pub fn check_phase_slot_rule(phase: Phase) {
    let slot = phase_slot(phase);
    assert(slot < 13 && (slot == 0 <==> phase == Phase::Inventory)); // checks phase_slot_rule with reconciliation_telemetry_client::check_phase_slot_rule in reconciliation_telemetry_cases::records_completed_and_cancelled_phase_samples_once
    let home = phase_slot(Phase::HomeInventory);
    assert(home == 5);
    let complete = phase_slot(Phase::Complete);
    assert(complete == 12);
}

pub fn check_phase_at_rule(slot: usize) {
    let phase = phase_at(slot);
    assert(phase.is_none() <==> slot >= 13); // checks phase_at_rule with reconciliation_telemetry_client::check_phase_at_rule in reconciliation_telemetry_cases::records_completed_and_cancelled_phase_samples_once
    let first = phase_at(0);
    assert(first == Some(Phase::Inventory));
    let last = phase_at(12);
    assert(last == Some(Phase::Complete));
    let absent = phase_at(13);
    assert(absent.is_none());
}

pub fn check_telemetry_counter_rule(total: u128) {
    let counts = telemetry_counter(total);
    assert(counts.1 <==> total > u64::MAX as u128); // checks telemetry_counter_rule with reconciliation_telemetry_client::check_telemetry_counter_rule in reconciliation_telemetry_cases::starts_once_and_completes_only_on_exact_reason
    assert(total <= u64::MAX as u128 ==> counts.0 as u128 == total);
    let full = telemetry_counter(u64::MAX as u128);
    assert(full == (u64::MAX, false));
    let wrapped = telemetry_counter(u64::MAX as u128 + 1);
    assert(wrapped == (0, true));
}

pub fn check_telemetry_millis_rule(nanos: u128) {
    let milliseconds = telemetry_millis(nanos);
    assert((nanos as int) < (u64::MAX as int + 1) * 1_000_000 ==> milliseconds as int == nanos as int / 1_000_000); // checks telemetry_millis_rule with reconciliation_telemetry_client::check_telemetry_millis_rule in reconciliation_telemetry_cases::records_completed_and_cancelled_phase_samples_once
    let truncated = telemetry_millis(1_999_999);
    assert(truncated == 1);
    let wrapped = telemetry_millis((u64::MAX as u128 + 1) * 1_000_000);
    assert(wrapped == 0);
}

pub fn check_next_attempt_rule(previous: u64) {
    let (number, first) = next_attempt(previous);
    assert(first <==> previous == 0); // checks next_attempt_rule with reconciliation_telemetry_client::check_next_attempt_rule in reconciliation_telemetry_cases::starts_once_and_completes_only_on_exact_reason
    assert(number as int == previous as int + 1);
    let first = next_attempt(0);
    assert(first == (1, true));
    let later = next_attempt(1);
    assert(later == (2, false));
}

pub fn check_recorded_sample_rule(before: Sample, sweep_items: u64, elapsed: u128, items: u64)
    requires before.nanos <= MAX_DURATION_NANOS, elapsed <= MAX_DURATION_NANOS,
{
    let after = recorded_sample(before, sweep_items, elapsed, items);
    assert(after.3 as int == sweep_items as int + items as int); // checks recorded_sample_rule with reconciliation_telemetry_client::check_recorded_sample_rule in reconciliation_telemetry_cases::records_completed_and_cancelled_phase_samples_once
    assert(after.0 as int == before.nanos as int + elapsed as int);
    assert(after.1 as int == before.operations as int + 1);
    assert(after.2 as int == before.items as int + items as int);
    let sample = Sample { items: 4, nanos: 10, operations: 2 };
    let completed = recorded_sample(sample, 8, 5, 3);
    assert(completed == (15, 3, 7, 11));
    let cancelled = recorded_sample(sample, 8, 5, 0);
    assert(cancelled == (15, 3, 4, 8));
}

pub fn check_duration_parts_rule(nanos: u128) {
    let result = duration_parts(nanos);
    assert(result.is_none() <==> nanos as int >= (u64::MAX as int + 1) * 1_000_000_000); // checks duration_parts_rule with reconciliation_telemetry_client::check_duration_parts_rule in reconciliation_telemetry_cases::records_completed_and_cancelled_phase_samples_once
    let largest = duration_parts((u64::MAX as u128 + 1) * 1_000_000_000 - 1);
    assert(largest == Some((u64::MAX, 999_999_999)));
    let invalid = duration_parts((u64::MAX as u128 + 1) * 1_000_000_000);
    assert(invalid.is_none());
}

pub fn check_phase_progress_rule(phase: Phase, operations: u64) {
    let result = phase_progress(phase, operations);
    assert(result <==> operations > 0 && phase != Phase::PlatformSpend && phase != Phase::Complete); // checks phase_progress_rule with reconciliation_telemetry_client::check_phase_progress_rule in reconciliation_telemetry_cases::records_completed_and_cancelled_phase_samples_once
    let seen = phase_progress(Phase::Authority, 1);
    assert(seen);
    let unseen = phase_progress(Phase::Authority, 0);
    assert(!unseen);
    let omitted = phase_progress(Phase::PlatformSpend, 1);
    assert(!omitted);
}

pub fn check_sweep_completed_rule(reason: &str) {
    let done = sweep_completed(reason);
    assert(done <==> reason@ == "complete"@); // checks sweep_completed_rule with reconciliation_telemetry_client::check_sweep_completed_rule in reconciliation_telemetry_cases::starts_once_and_completes_only_on_exact_reason
    let finished = sweep_completed("complete");
    assert(finished);
    let cancelled = sweep_completed("cancelled");
    assert(!cancelled);
    let extra = sweep_completed("complete ");
    assert(!extra);
}

pub fn check_scope_sample_rule(samples: &[Sample; 13])
    requires forall|i: int| 0 <= i < 13 ==> #[trigger] samples@[i].nanos <= MAX_DURATION_NANOS,
{
    let shard = scope_sample(samples, Scope::Shard);
    assert(shard.items as int == samples@[1].items as int + samples@[8].items as int); // checks scope_sample_rule with reconciliation_telemetry_client::check_scope_sample_rule in reconciliation_telemetry_cases::records_completed_and_cancelled_phase_samples_once
    assert(shard.observed <==> samples@[1].operations > 0 || samples@[8].operations > 0);
    let global = scope_sample(samples, Scope::Global);
    assert(global.nanos as int == samples@[2].nanos as int + samples@[3].nanos as int + samples@[4].nanos as int + samples@[5].nanos as int);
    assert(global.observed <==> samples@[2].operations > 0 || samples@[3].operations > 0 || samples@[4].operations > 0 || samples@[5].operations > 0);

    let empty = Sample { items: 0, nanos: 0, operations: 0 };
    let authority = Sample { items: 2, nanos: 3, operations: 1 };
    let home = Sample { items: 0, nanos: 7, operations: 1 };
    let example = [empty, authority, empty, empty, empty, home, empty, empty, empty, empty, empty, empty, empty];
    let present = scope_sample(&example, Scope::Global);
    assert(present.observed && present.items == 0 && present.nanos == 7);
    let samples = [empty; 13];
    let absent = scope_sample(&samples, Scope::Shard);
    assert(!absent.observed && absent.items == 0 && absent.nanos == 0);
}

pub fn check_attempt_items_rule(samples: &[Sample; 13]) {
    let total = attempt_items(samples);
    proof { reveal_with_fuel(prefix_items, 15); }
    assert(total as int >= samples@[12].items as int); // checks attempt_items_rule with reconciliation_telemetry_client::check_attempt_items_rule in reconciliation_telemetry_cases::records_completed_and_cancelled_phase_samples_once
    let empty = Sample { items: 0, nanos: 0, operations: 0 };
    let complete = Sample { items: 5, nanos: 0, operations: 1 };
    let bookend = [empty, empty, empty, empty, empty, empty, empty, empty, empty, empty, empty, empty, complete];
    let result = attempt_items(&bookend);
    proof { reveal_with_fuel(prefix_items, 15); }
    assert(result == 5);
    let zero = attempt_items(&[empty; 13]);
    assert(zero == 0);
}
}
