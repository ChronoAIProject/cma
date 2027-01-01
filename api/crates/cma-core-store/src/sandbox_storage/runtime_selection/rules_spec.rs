verus! {

pub open spec fn highest_generation(high_water: u64) -> int {
    if high_water == 0 { 1 } else { high_water as int }
}

pub open spec fn held_generation_rule(held: Option<u64>, high_water: u64, generation: u64) -> bool {
    generation as int == match held {
        Some(own) => own as int,
        None => highest_generation(high_water),
    }
}

pub open spec fn holds_generation(runtime: Option<HeldRuntime>, high_water: u64, generation: u64) -> bool {
    runtime matches Some(held) && generation as int == match held.generation {
        Some(own) => own as int,
        None => highest_generation(high_water),
    }
}

pub open spec fn allocation_route_rule(runtime: Option<HeldRuntime>, high_water: u64, generation: u64, backfill_pending: bool, route: AllocationRoute) -> bool {
    match route {
        AllocationRoute::Held(backend) => holds_generation(runtime, high_water, generation) && backend == runtime->0.backend,
        AllocationRoute::Superseded => !holds_generation(runtime, high_water, generation) && generation < highest_generation(high_water),
        AllocationRoute::AskMigration => !holds_generation(runtime, high_water, generation) && backfill_pending && generation == highest_generation(high_water),
        AllocationRoute::Default => !holds_generation(runtime, high_water, generation) && generation >= highest_generation(high_water)
            && (backfill_pending ==> generation > highest_generation(high_water)),
    }
}

pub open spec fn unmigrated_backend_rule(initialized: bool, default: Backend, backend: Backend) -> bool {
    if initialized { backend == default } else { backend is Opensandbox }
}

pub open spec fn retained_route_target_rule(runtime: Option<HeldRuntime>, high_water: u64, native: bool, initialized: bool, status: SandboxStatus, target: Option<(u64, Option<Backend>)>) -> bool {
    match (runtime, target) {
        (Some(held), Some((generation, backend))) => holds_generation(runtime, high_water, generation) && backend == Some(held.backend),
        (Some(_), None) => false,
        (None, Some((generation, backend))) => {
            &&& generation as int == highest_generation(high_water)
            &&& if native { backend is None && !initialized && !(status is Retired) } else { backend == Some(Backend::Opensandbox) }
        },
        (None, None) => native && (initialized || status is Retired),
    }
}

pub open spec fn migration_receipt_rule(row: Option<(Option<i64>, Option<&str>)>, deployment: &str, receipt: MigrationReceipt) -> bool {
    let exact = row matches Some((schema, recorded)) && schema == Some(1i64) && (recorded matches Some(text) && text@ == deployment@);
    match receipt {
        MigrationReceipt::Absent => row is None,
        MigrationReceipt::Recorded => exact,
        MigrationReceipt::Invalid => row is Some && !exact,
    }
}

pub open spec fn routing_start_rule(allocate_new: bool, initialized: bool, start: RoutingStart) -> bool {
    match start {
        RoutingStart::Refuse => allocate_new && !initialized,
        RoutingStart::Backfill => !allocate_new && !initialized,
        RoutingStart::Ready => initialized,
    }
}

pub open spec fn cutover_covered_rule(wanted: Option<&str>, recorded: Option<&str>, proved: Option<u64>, revision: u64, covered: bool) -> bool {
    covered == match wanted {
        Some(id) => recorded matches Some(found) && found@ == id@,
        None => proved == Some(revision),
    }
}

pub open spec fn retained_walk_rule(allocate_new: bool, initialized: bool, paused: bool, walk: RetainedWalk) -> bool {
    &&& walk.cutover == (allocate_new && !initialized && !paused)
    &&& walk.batch == (if walk.cutover { 128u32 } else { 16u32 })
}

pub open spec fn fence_renewal_due_rule(cutover: bool, seconds: u64, due: bool) -> bool {
    due == (cutover && seconds >= 5)
}

pub open spec fn route_wanted_rule(allocate_new: bool, initialized: bool, running: bool, wanted: bool) -> bool {
    !wanted <==> allocate_new && initialized && !running
}

pub open spec fn batch_is_full_rule(rows: usize, batch: u32, full: bool) -> bool {
    full == (rows as int == batch as int)
}

pub open spec fn cutover_recorded_rule(routes: usize, retired: usize, recorded: bool) -> bool {
    !recorded <==> routes == 0 && retired == 0
}

pub open spec fn route_missing_rule(allocate_new: bool, initialized: bool, running: bool, covered: bool, missing: bool) -> bool {
    missing <==> !covered && !(allocate_new && initialized && !running)
}

pub open spec fn batch_pause_rule<T>(full: bool, pause: Option<T>, rest: Option<T>) -> bool {
    rest == if full { pause } else { None::<T> }
}

}
