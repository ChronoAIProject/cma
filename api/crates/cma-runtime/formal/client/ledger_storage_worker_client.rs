use cma_runtime::ledger_storage_worker::{
    reserve_target, worker_reclaim_due, worker_releases_reserve, ReserveTarget,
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

}
