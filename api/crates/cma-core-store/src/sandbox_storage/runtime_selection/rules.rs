//! Which provider serves a Sandbox generation that has no recorded route yet, and when routing may start.
use super::super::runtime_route::rules::Backend;
use cma_sandbox_domain::status::SandboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Rows per read during the native cutover, which visits every Sandbox before the process starts.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const CUTOVER_BATCH: u32 = 128;
/// Rows per read during the later reconciliation, which runs beside normal work.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RECONCILE_BATCH: u32 = 16;
/// Seconds after which the cutover confirms its migration lease again.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const FENCE_RENEWAL_SECONDS: u64 = 5;

/// The runtime that a Sandbox holds: its own generation, when it was recorded, and its provider.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HeldRuntime {
    pub generation: Option<u64>,
    pub backend: Backend,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AllocationRoute {
    Held(Backend),
    Superseded,
    AskMigration,
    Default,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MigrationReceipt {
    Absent,
    Recorded,
    Invalid,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RoutingStart {
    Refuse,
    Backfill,
    Ready,
}

/// How the retained Sandboxes are read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RetainedWalk {
    pub cutover: bool,
    pub batch: u32,
}

/// Rule — Generations count from one, and a runtime without its own generation has the highest one.
#[cfg_attr(verus_keep_ghost, verus_spec(generation => ensures held_generation_rule(held, high_water, generation)))]
pub fn held_generation(held: Option<u64>, high_water: u64) -> u64 {
    match held {
        Some(generation) => generation,
        None if high_water == 0 => 1,
        None => high_water,
    }
}

/// Rule — The held runtime decides its own generation. An older generation is superseded, and only the highest one may ask for the migration.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures allocation_route_rule(runtime, high_water, generation, backfill_pending, route)))]
pub fn allocation_route(
    runtime: Option<HeldRuntime>,
    high_water: u64,
    generation: u64,
    backfill_pending: bool,
) -> AllocationRoute {
    if let Some(runtime) = runtime {
        if held_generation(runtime.generation, high_water) == generation {
            return AllocationRoute::Held(runtime.backend);
        }
    }
    let highest = held_generation(None, high_water);
    if generation < highest {
        AllocationRoute::Superseded
    } else if backfill_pending && generation == highest {
        AllocationRoute::AskMigration
    } else {
        AllocationRoute::Default
    }
}

/// Rule — Before the migration receipt exists, a retained generation stays on OpenSandbox. After it, the caller's default holds.
#[cfg_attr(verus_keep_ghost, verus_spec(backend => ensures unmigrated_backend_rule(initialized, default, backend)))]
pub fn unmigrated_backend(initialized: bool, default: Backend) -> Backend {
    if initialized {
        default
    } else {
        Backend::Opensandbox
    }
}

/// Rule — A held runtime keeps its provider. Without one, OpenSandbox routing records the highest generation, and native routing leaves the choice open unless the Sandbox is retired or routing has started.
#[cfg_attr(verus_keep_ghost, verus_spec(target => ensures retained_route_target_rule(runtime, high_water, native, initialized, status, target)))]
pub fn retained_route_target(
    runtime: Option<HeldRuntime>,
    high_water: u64,
    native: bool,
    initialized: bool,
    status: SandboxStatus,
) -> Option<(u64, Option<Backend>)> {
    match runtime {
        Some(runtime) => Some((
            held_generation(runtime.generation, high_water),
            Some(runtime.backend),
        )),
        None if !native => Some((
            held_generation(None, high_water),
            Some(Backend::Opensandbox),
        )),
        None if initialized || matches!(status, SandboxStatus::Retired) => None,
        None => Some((held_generation(None, high_water), None)),
    }
}

/// Rule — A migration receipt counts only with schema 1 and the same deployment. Any other row is an error, not an absent receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(receipt => ensures migration_receipt_rule(row, deployment, receipt)))]
pub fn migration_receipt(
    row: Option<(Option<i64>, Option<&str>)>,
    deployment: &str,
) -> MigrationReceipt {
    match row {
        None => MigrationReceipt::Absent,
        Some((Some(1), Some(recorded))) if recorded == deployment => MigrationReceipt::Recorded,
        Some(_) => MigrationReceipt::Invalid,
    }
}

/// Rule — Native allocation starts only after the migration receipt. OpenSandbox allocation without it starts the backfill.
#[cfg_attr(verus_keep_ghost, verus_spec(start => ensures routing_start_rule(allocate_new, initialized, start)))]
pub fn routing_start(allocate_new: bool, initialized: bool) -> RoutingStart {
    if initialized {
        RoutingStart::Ready
    } else if allocate_new {
        RoutingStart::Refuse
    } else {
        RoutingStart::Backfill
    }
}

/// Rule — The generation that needs a route is covered only by exactly that recorded route. A Sandbox that needs none is covered only at exactly the revision that was read.
#[cfg_attr(verus_keep_ghost, verus_spec(covered => ensures cutover_covered_rule(wanted, recorded, proved, revision, covered)))]
pub fn cutover_covered(
    wanted: Option<&str>,
    recorded: Option<&str>,
    proved: Option<u64>,
    revision: u64,
) -> bool {
    match (wanted, recorded, proved) {
        (Some(wanted), Some(recorded), _) => wanted == recorded,
        (Some(_), None, _) => false,
        (None, _, Some(proved)) => proved == revision,
        (None, _, None) => false,
    }
}

/// Rule — Only the first native start without a receipt and without pauses is the cutover, and only the cutover reads the large batch.
#[cfg_attr(verus_keep_ghost, verus_spec(walk => ensures retained_walk_rule(allocate_new, initialized, paused, walk)))]
pub fn retained_walk(allocate_new: bool, initialized: bool, paused: bool) -> RetainedWalk {
    let cutover = allocate_new && !initialized && !paused;
    RetainedWalk {
        cutover,
        batch: if cutover {
            CUTOVER_BATCH
        } else {
            RECONCILE_BATCH
        },
    }
}

/// Rule — Only the cutover renews its migration lease, once five seconds have passed since the last time.
#[cfg_attr(verus_keep_ghost, verus_spec(due => ensures fence_renewal_due_rule(cutover, seconds, due)))]
pub fn fence_renewal_due(cutover: bool, seconds: u64) -> bool {
    cutover && seconds >= FENCE_RENEWAL_SECONDS
}

/// Rule — Every retained Sandbox needs a route, except one without a runtime once native routing has started.
#[cfg_attr(verus_keep_ghost, verus_spec(wanted => ensures route_wanted_rule(allocate_new, initialized, running, wanted)))]
pub fn route_wanted(allocate_new: bool, initialized: bool, running: bool) -> bool {
    !allocate_new || !initialized || running
}

/// Rule — A batch is full when it holds exactly the number of rows that was asked for.
#[cfg_attr(verus_keep_ghost, verus_spec(full => ensures batch_is_full_rule(rows, batch, full)))]
pub fn batch_is_full(rows: usize, batch: u32) -> bool {
    rows as u64 == batch as u64
}

/// Rule — A route id is looked up only in a cutover proof that holds a route or a retired Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(recorded => ensures cutover_recorded_rule(routes, retired, recorded)))]
pub fn cutover_recorded(routes: usize, retired: usize) -> bool {
    routes > 0 || retired > 0
}

/// Rule — A route is missing where one is wanted and the cutover proof covers none.
#[cfg_attr(verus_keep_ghost, verus_spec(missing => ensures route_missing_rule(allocate_new, initialized, running, covered, missing)))]
pub fn route_missing(allocate_new: bool, initialized: bool, running: bool, covered: bool) -> bool {
    route_wanted(allocate_new, initialized, running) && !covered
}

/// Rule — The walk rests only after a full batch, for exactly the time that was asked for.
#[cfg_attr(verus_keep_ghost, verus_spec(rest => ensures batch_pause_rule(full, pause, rest)))]
pub fn batch_pause<T>(full: bool, pause: Option<T>) -> Option<T> {
    if full {
        pause
    } else {
        None
    }
}
