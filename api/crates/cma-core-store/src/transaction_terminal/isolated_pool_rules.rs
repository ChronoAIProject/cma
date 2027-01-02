//! Decide how to initialize, rotate and retire isolated driver epochs.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("isolated_pool_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ClientSource<I, F> {
    Isolated(I),
    Fallback(F),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct EpochRecord<C, R> {
    pub epoch: u64,
    pub client: C,
    pub owns_client: bool,
    pub reaper: Option<R>,
    pub retired: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(record => ensures epoch_record_rule(epoch, source, record)))]
pub fn epoch_record<C, R>(epoch: u64, source: ClientSource<(C, R), C>) -> EpochRecord<C, R> {
    let (client, owns_client, reaper) = match source {
        ClientSource::Isolated((client, reaper)) => (client, true, Some(reaper)),
        ClientSource::Fallback(client) => (client, false, None),
    };
    EpochRecord {
        epoch,
        client,
        owns_client,
        reaper,
        retired: false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures epoch_build_source_rule(source, epoch, plan)))]
pub fn epoch_build_source<I, F>(
    source: &ClientSource<I, F>,
    epoch: u64,
) -> ClientSource<(&I, u64), (&F, u64)> {
    match source {
        ClientSource::Isolated(factory) => ClientSource::Isolated((factory, epoch)),
        ClientSource::Fallback(client) => ClientSource::Fallback((client, epoch)),
    }
}

/// Rule — Only a pool with its own client factory builds isolated clients.
#[cfg_attr(verus_keep_ghost, verus_spec(isolated => ensures isolated_source_rule(source, isolated)))]
pub fn isolated_source<I, F>(source: &ClientSource<I, F>) -> bool {
    matches!(source, ClientSource::Isolated(_))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetirementAccess {
    LeaveFallback,
    MarkOwned,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct EpochRotation {
    pub replacement: u64,
    pub next: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PoolState<T> {
    pub current: Option<T>,
    pub next_epoch: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(epoch => ensures prebuild_epoch_rule(runtime_available, epoch)))]
pub fn prebuild_epoch(runtime_available: bool) -> Option<u64> {
    if runtime_available {
        Some(1)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(state => ensures initial_pool_state_rule(prebuilt, state)))]
pub fn initial_pool_state<T>(prebuilt: Option<T>) -> PoolState<T> {
    let next_epoch = if prebuilt.is_some() { 2 } else { 1 };
    PoolState {
        current: prebuilt,
        next_epoch,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures isolated_checkout_rule(current, next, plan)))]
pub fn checkout_plan<T>(current: Option<T>, next: u64) -> Result<T, EpochRotation> {
    match current {
        Some(current) => Ok(current),
        None => Err(EpochRotation {
            replacement: next,
            next: next.saturating_add(1),
        }),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetiredQueuePlan {
    pub evict_oldest: bool,
    pub start_worker: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures retired_queue_rule(queued, worker_running, plan)))]
pub fn retired_queue_plan(queued: usize, worker_running: bool) -> RetiredQueuePlan {
    RetiredQueuePlan {
        evict_oldest: queued >= 128,
        start_worker: !worker_running,
    }
}

/// A borrowed client has no retirement observation.
#[cfg_attr(verus_keep_ghost, verus_spec(send => ensures retired_client_handoff_rule(owned_retired, has_reaper, send)))]
pub fn handoff_retired_client(owned_retired: Option<bool>, has_reaper: bool) -> bool {
    matches!(owned_retired, Some(true)) && has_reaper
}

#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures epoch_ownership_rule(owned, action)))]
pub fn retirement_access(owned: bool) -> RetirementAccess {
    if owned {
        RetirementAccess::MarkOwned
    } else {
        RetirementAccess::LeaveFallback
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures isolated_epoch_rotation_rule(active, failed, next, result)))]
pub fn rotation_plan(active: Option<u64>, failed: u64, next: u64) -> Option<EpochRotation> {
    if crate::rules::failed_epoch_is_current(active, failed) {
        Some(EpochRotation {
            replacement: next,
            next: next.saturating_add(1),
        })
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReaperRuntime<R, E> {
    Idle,
    Spawn(R),
    DrainWithoutWorker(E),
}

/// Rule — Start the reaper only with a current runtime and keep the lookup error on the drain path.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures retired_reaper_runtime_rule(observed, action)))]
pub fn retired_reaper_runtime<R, E>(observed: Option<Result<R, E>>) -> ReaperRuntime<R, E> {
    match observed {
        None => ReaperRuntime::Idle,
        Some(Ok(runtime)) => ReaperRuntime::Spawn(runtime),
        Some(Err(error)) => ReaperRuntime::DrainWithoutWorker(error),
    }
}

/// Rule — Start with the exact prebuilt epoch, retain its original failure, or defer when no prebuild ran.
#[cfg_attr(verus_keep_ghost, verus_spec(initial => ensures initial_factory_result_rule(observed, initial)))]
pub fn initial_factory_result<T, E>(observed: Option<Result<T, E>>) -> (Option<T>, Option<E>) {
    match observed {
        Some(Ok(epoch)) => (Some(epoch), None),
        Some(Err(error)) => (None, Some(error)),
        None => (None, None),
    }
}
