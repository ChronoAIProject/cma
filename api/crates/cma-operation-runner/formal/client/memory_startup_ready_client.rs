use cma_operation_runner::fenced_timeout::memory_startup_ready_rules::{
    memory_ready_authority, memory_ready_clear_legacy_message, memory_ready_log_slots, memory_ready_step, MemoryReadyAuthority, MemoryReadyClaimChecks,
    MemoryReadyCommand, MemoryReadyObservation, MemoryReadyReplay, MemoryReadyStep,
};
use cma_sandbox_domain::lease::ActiveOpLease;
use vstd::prelude::*;

verus! {

use cma_sandbox_domain::lease::lease_facts;

pub fn check_memory_ready_authority(stale: &ActiveOpLease, exact: &ActiveOpLease)
    requires lease_facts(stale).2 > lease_facts(exact).2, lease_facts(exact).7 is Executing,
{
    let selected_stale = memory_ready_authority(Some(stale), Some(exact), exact);
    let selected_live = memory_ready_authority(Some(exact), Some(stale), exact);
    let retained = memory_ready_authority(None, Some(exact), exact);
    let missing = memory_ready_authority(None, None, exact);
    assert(selected_stale is StaleFence && (selected_live matches MemoryReadyAuthority::Match(lease) && lease == exact) && (retained matches MemoryReadyAuthority::Match(lease) && lease == exact) && missing is Missing); // checks memory_ready_authority_result with memory_startup_ready_client::check_memory_ready_authority in memory_startup_ready::selected_ready_authority_respects_stale_fence_priority
}

pub fn check_memory_ready_step() {
    let claim = MemoryReadyClaimChecks { retained_epoch: Some(3), claimed_epoch: Some(3), hold_matches: None, receipt_matches: None };
    let first = memory_ready_step(MemoryReadyObservation::Claim(claim));
    let second = memory_ready_step(MemoryReadyObservation::Claim(MemoryReadyClaimChecks { hold_matches: Some(true), ..claim }));
    let wrong_hold = memory_ready_step(MemoryReadyObservation::Claim(MemoryReadyClaimChecks { hold_matches: Some(false), receipt_matches: Some(true), ..claim }));
    let wrong_epoch = memory_ready_step(MemoryReadyObservation::Claim(MemoryReadyClaimChecks { claimed_epoch: None, hold_matches: Some(true), receipt_matches: Some(true), ..claim }));
    let checked = memory_ready_step(MemoryReadyObservation::Claim(MemoryReadyClaimChecks { hold_matches: Some(true), receipt_matches: Some(true), ..claim }));
    let invalid = memory_ready_step(MemoryReadyObservation::Proof { valid_open: false, valid_timestamp: Some(true) });
    let timestamp = memory_ready_step(MemoryReadyObservation::Proof { valid_open: true, valid_timestamp: None });
    let retained = MemoryReadyReplay::Retained { proof_matches: true, source_matches: true, readback: Some(true) };
    let replay = memory_ready_step(MemoryReadyObservation::Pinned { pin_matches: true, prior: retained });
    let unresolved = memory_ready_step(MemoryReadyObservation::Pinned { pin_matches: false, prior: MemoryReadyReplay::Retained { proof_matches: true, source_matches: true, readback: Some(true) } });
    let superseded = memory_ready_step(MemoryReadyObservation::Pinned { pin_matches: true, prior: MemoryReadyReplay::Retained { proof_matches: true, source_matches: false, readback: Some(true) } });
    let live = memory_ready_step(MemoryReadyObservation::Live { routed_receiver: true, hierarchy_matches: Some(true), now_ms: 3, lease_until_ms: 4, deadline_ms: 5 });
    let equality = memory_ready_step(MemoryReadyObservation::Live { routed_receiver: true, hierarchy_matches: Some(true), now_ms: 4, lease_until_ms: 4, deadline_ms: 5 });
    let log = memory_ready_step(MemoryReadyObservation::Log { expected: 7, count: Some(7), head: Some(8) });
    let command = MemoryReadyCommand { has_release: false, command_key_matches: None, record_matches: None };
    let key = memory_ready_step(MemoryReadyObservation::Command { first: Some(command) });
    let record = memory_ready_step(MemoryReadyObservation::Command { first: Some(MemoryReadyCommand { command_key_matches: Some(true), ..command }) });
    let already_released = memory_ready_step(MemoryReadyObservation::Command { first: Some(MemoryReadyCommand { has_release: true, command_key_matches: Some(true), record_matches: Some(true) }) });
    let writes = memory_ready_step(MemoryReadyObservation::Command { first: Some(MemoryReadyCommand { command_key_matches: Some(true), record_matches: Some(true), ..command }) });
    assert(first is ReadHold && second is ReadReceipt && wrong_hold is Superseded && wrong_epoch is Superseded && checked is CheckProof && invalid is InvalidProof && timestamp is ReadTimestamp && replay is Replayed && unresolved is Unresolved && superseded is Superseded && live is ReadLog && equality is Superseded && log is SequenceConflict && key is ReadCommandKey && record is ReadCommandRecord && already_released is Superseded && writes is StageWrites); // checks memory_ready_step_result with memory_startup_ready_client::check_memory_ready_step in memory_startup_ready::publication_steps_keep_replay_and_first_command_before_writes
}

pub fn check_ready_legacy_message() {
    let command = 8u64;
    let absent = memory_ready_clear_legacy_message(None::<Option<&u64>>);
    let legacy = memory_ready_clear_legacy_message(Some(None::<&u64>));
    let bound = memory_ready_clear_legacy_message(Some(Some(&command)));
    assert(!absent && legacy && !bound); // checks memory_ready_legacy_message_result with memory_startup_ready_client::check_ready_legacy_message in memory_startup_ready::message_binding_and_both_log_slots_are_preserved
}

pub fn check_ready_log_slots() {
    let valid = memory_ready_log_slots(u64::MAX - 2);
    let overflow = memory_ready_log_slots(u64::MAX - 1);
    let both = memory_ready_log_slots(7);
    assert((valid matches Some(slots) && slots@[0] == u64::MAX - 1 && slots@[1] == u64::MAX) && overflow is None && (both matches Some(slots) && slots@[0] == 8 && slots@[1] == 9)); // checks memory_ready_log_slots_result with memory_startup_ready_client::check_ready_log_slots in memory_startup_ready::message_binding_and_both_log_slots_are_preserved
}

}
