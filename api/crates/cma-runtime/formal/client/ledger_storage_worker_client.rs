use cma_runtime::ledger_storage_worker::{
    reclaim_poll, reserve_target, worker_open, worker_reclaim_due, worker_releases_reserve,
    worker_send, worker_validation, ReclaimAction, ReclaimPoll, ReserveTarget, WorkerOpen,
    WorkerSend, WorkerValidation,
};
use vstd::prelude::*;

verus! {

pub fn check_worker_reclaim() {
    let due = worker_reclaim_due(Some(1u8), 300, 44);
    let early = worker_reclaim_due(Some(1u8), 300, 45);
    let reversed = worker_reclaim_due(Some(1u8), 0, 1);
    let unbound = worker_reclaim_due(None::<u8>, 512, 0);
    assert(due == Some(1u8) && early.is_none() && reversed.is_none() && unbound.is_none()); // checks worker_reclaim_rule with ledger_storage_worker_client::check_worker_reclaim in ledger_storage_worker::reclaim_requires_original_store_and_exact_elapsed_changes
}

pub fn check_worker_reserve() {
    let admitted = worker_releases_reserve(Some(b"mutation_ledger_storage_hold"));
    let other = worker_releases_reserve(Some(b"mutation_ledger_storage_invalid"));
    let success = worker_releases_reserve(None);
    assert(admitted && !other && !success); // checks worker_reserve_rule with ledger_storage_worker_client::check_worker_reserve in ledger_storage_worker::only_the_storage_hold_releases_reserve
}

pub fn check_reserve_target() {
    let anchored = reserve_target(1u8, Some(2u8));
    let native = reserve_target(1u8, None::<u8>);
    assert(anchored == ReserveTarget::Anchored(2u8) && native == ReserveTarget::Native(1u8)); // checks reserve_target_rule with ledger_storage_worker_client::check_reserve_target in ledger_storage_worker::held_directory_keeps_the_reserve_release_target
}

pub fn check_reclaim_poll() {
    let work = reclaim_poll(ReclaimPoll::Message(9u8), 1u8, 300);
    let idle = reclaim_poll(ReclaimPoll::<u8>::Idle, 1u8, 300);
    let closed = reclaim_poll(ReclaimPoll::<u8>::Closed, 1u8, 300);
    assert(work == ReclaimAction::Dispatch(9u8) && idle == ReclaimAction::Reclaim(1u8, 300) && closed is Stop); // checks reclaim_poll_rule with ledger_storage_worker_client::check_reclaim_poll in ledger_storage_worker::queued_work_precedes_idle_reclaim
}

pub fn check_worker_send() {
    let sent = worker_send(WorkerSend::Sent);
    let full = worker_send(WorkerSend::Full);
    let closed = worker_send(WorkerSend::Closed);
    assert(sent is Accepted && full is Busy && closed is Hold); // checks worker_send_rule with ledger_storage_worker_client::check_worker_send in ledger_storage_worker::queue_full_and_worker_closed_are_distinct
}

pub fn check_worker_validation() {
    let approved = worker_validation(8u8, Ok::<(),u8>(()));
    let refused = worker_validation(9u8, Err::<(),u8>(4));
    assert(approved == WorkerValidation::Keep(8u8) && refused == WorkerValidation::CloseAndRefuse(9u8, 4u8)); // checks worker_validation_rule with ledger_storage_worker_client::check_worker_validation in ledger_storage_worker::validation_refusal_keeps_the_worker_and_original_error
}

pub fn check_worker_open() {
    let native = worker_open(1u8, true, Some(2u8), None::<u8>);
    let anchored = worker_open(1u8, true, Some(2u8), Some(3u8));
    assert(native == WorkerOpen::Native(1u8, true, Some(2u8)) && anchored == WorkerOpen::Anchored(3u8)); // checks worker_open_rule with ledger_storage_worker_client::check_worker_open in ledger_storage_worker::worker_opens_the_original_held_source
}

}
