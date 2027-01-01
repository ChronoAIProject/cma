use cma_core_store::sandbox_storage::runtime_route::rules::Backend;
use cma_core_store::sandbox_storage::runtime_selection::rules::{
    allocation_route, batch_is_full, batch_pause, cutover_covered, cutover_recorded,
    fence_renewal_due, held_generation, migration_receipt, retained_route_target, retained_walk,
    route_missing, route_wanted, routing_start, unmigrated_backend, AllocationRoute, HeldRuntime,
    MigrationReceipt, RoutingStart,
};
use cma_sandbox_domain::status::SandboxStatus;

const NATIVE: Backend = Backend::AgentSandbox;
const COMPATIBLE: Backend = Backend::Opensandbox;

fn held(generation: Option<u64>, backend: Backend) -> Option<HeldRuntime> {
    Some(HeldRuntime {
        generation,
        backend,
    })
}

#[test]
fn a_runtime_without_a_generation_has_the_highest_one() {
    assert_eq!(held_generation(Some(7), 9), 7);
    assert_eq!(held_generation(Some(0), 9), 0);
    assert_eq!(held_generation(None, 9), 9);
    assert_eq!(held_generation(None, 0), 1);
}

#[test]
fn the_held_runtime_decides_before_the_generation_is_compared() {
    let runtime = held(Some(3), NATIVE);
    assert_eq!(
        allocation_route(runtime, 9, 3, true),
        AllocationRoute::Held(NATIVE)
    );
    assert_eq!(
        allocation_route(runtime, 9, 4, true),
        AllocationRoute::Superseded
    );
    assert_eq!(
        allocation_route(held(None, COMPATIBLE), 9, 9, true),
        AllocationRoute::Held(COMPATIBLE)
    );
    assert_eq!(
        allocation_route(None, 9, 8, true),
        AllocationRoute::Superseded
    );
    assert_eq!(
        allocation_route(None, 9, 9, true),
        AllocationRoute::AskMigration
    );
    assert_eq!(
        allocation_route(None, 9, 9, false),
        AllocationRoute::Default
    );
    assert_eq!(
        allocation_route(None, 9, 10, true),
        AllocationRoute::Default
    );
    assert_eq!(
        allocation_route(None, 0, 0, true),
        AllocationRoute::Superseded
    );
    assert_eq!(
        allocation_route(None, 0, 1, true),
        AllocationRoute::AskMigration
    );
}

#[test]
fn a_retained_generation_stays_on_opensandbox_until_the_receipt() {
    for default in [NATIVE, COMPATIBLE] {
        assert_eq!(unmigrated_backend(false, default), COMPATIBLE);
        assert_eq!(unmigrated_backend(true, default), default);
    }
}

#[test]
fn only_native_routing_leaves_a_generation_without_a_provider() {
    for status in [
        SandboxStatus::Active,
        SandboxStatus::Paused,
        SandboxStatus::Failed,
        SandboxStatus::Retired,
    ] {
        for initialized in [false, true] {
            assert_eq!(
                retained_route_target(held(Some(3), NATIVE), 9, true, initialized, status),
                Some((3, Some(NATIVE)))
            );
            assert_eq!(
                retained_route_target(None, 9, false, initialized, status),
                Some((9, Some(COMPATIBLE)))
            );
        }
        let open = (status != SandboxStatus::Retired).then_some((9, None));
        assert_eq!(retained_route_target(None, 9, true, false, status), open);
        assert_eq!(retained_route_target(None, 9, true, true, status), None);
    }
}

#[test]
fn a_receipt_of_another_schema_or_deployment_is_an_error() {
    assert_eq!(migration_receipt(None, "here"), MigrationReceipt::Absent);
    assert_eq!(
        migration_receipt(Some((Some(1), Some("here"))), "here"),
        MigrationReceipt::Recorded
    );
    for row in [
        (Some(2), Some("here")),
        (None, Some("here")),
        (Some(1), Some("there")),
        (Some(1), None),
    ] {
        assert_eq!(
            migration_receipt(Some(row), "here"),
            MigrationReceipt::Invalid
        );
    }
}

#[test]
fn native_allocation_waits_for_the_migration_receipt() {
    assert_eq!(routing_start(true, false), RoutingStart::Refuse);
    assert_eq!(routing_start(false, false), RoutingStart::Backfill);
    assert_eq!(routing_start(true, true), RoutingStart::Ready);
    assert_eq!(routing_start(false, true), RoutingStart::Ready);
}

#[test]
fn only_the_exact_route_or_the_exact_revision_covers_a_sandbox() {
    assert!(cutover_covered(Some("route"), Some("route"), None, 5));
    assert!(!cutover_covered(Some("route"), Some("other"), Some(5), 5));
    assert!(!cutover_covered(Some("route"), None, Some(5), 5));
    assert!(cutover_covered(None, None, Some(5), 5));
    assert!(cutover_covered(None, Some("other"), Some(5), 5));
    assert!(!cutover_covered(None, None, Some(5), 6));
    assert!(!cutover_covered(None, None, Some(5), 4));
    assert!(!cutover_covered(None, None, None, 0));
    assert!(cutover_recorded(1, 0) && cutover_recorded(0, 1) && !cutover_recorded(0, 0));
}

#[test]
fn only_the_first_native_start_is_the_cutover() {
    for allocate_new in [false, true] {
        for initialized in [false, true] {
            for paused in [false, true] {
                let walk = retained_walk(allocate_new, initialized, paused);
                assert_eq!(walk.cutover, allocate_new && !initialized && !paused);
                assert_eq!(walk.batch, if walk.cutover { 128 } else { 16 });
            }
        }
    }
    for (seconds, due) in [(0, false), (4, false), (5, true), (u64::MAX, true)] {
        assert_eq!(fence_renewal_due(true, seconds), due);
        assert!(!fence_renewal_due(false, seconds));
    }
}

#[test]
fn an_idle_sandbox_needs_no_route_after_the_native_start() {
    for allocate_new in [false, true] {
        for initialized in [false, true] {
            assert!(route_wanted(allocate_new, initialized, true));
            assert_eq!(
                route_wanted(allocate_new, initialized, false),
                !(allocate_new && initialized)
            );
            for running in [false, true] {
                assert!(!route_missing(allocate_new, initialized, running, true));
                assert_eq!(
                    route_missing(allocate_new, initialized, running, false),
                    running || !(allocate_new && initialized)
                );
            }
        }
    }
    assert!(batch_is_full(16, 16) && batch_is_full(128, 128));
    assert!(!batch_is_full(15, 16) && !batch_is_full(0, 16));
    assert_eq!(batch_pause(true, Some(5)), Some(5));
    assert_eq!(batch_pause(false, Some(5)), None);
    assert_eq!(batch_pause(true, None::<u8>), None);
}

#[test]
fn every_small_input_gets_the_answer_of_the_original_expressions() {
    let generations = [None, Some(0), Some(1), Some(2), Some(3), Some(u64::MAX)];
    let statuses = [
        SandboxStatus::Active,
        SandboxStatus::Paused,
        SandboxStatus::Retired,
    ];
    for high_water in [0, 1, 2, 3, u64::MAX] {
        let highest = high_water.max(1);
        for runtime in generations
            .iter()
            .flat_map(|own| [held(*own, NATIVE), held(*own, COMPATIBLE)])
            .chain([None])
        {
            for generation in [0, 1, 2, 3, 4, u64::MAX] {
                for pending in [false, true] {
                    let own = runtime
                        .filter(|held| held.generation.unwrap_or(highest) == generation)
                        .map(|held| held.backend);
                    let expected = match own {
                        Some(backend) => AllocationRoute::Held(backend),
                        None if generation < highest => AllocationRoute::Superseded,
                        None if pending && generation == highest => AllocationRoute::AskMigration,
                        None => AllocationRoute::Default,
                    };
                    assert_eq!(
                        allocation_route(runtime, high_water, generation, pending),
                        expected
                    );
                }
            }
            for (native, initialized) in
                [(false, false), (false, true), (true, false), (true, true)]
            {
                for status in statuses {
                    let expected = match runtime {
                        Some(held) => {
                            Some((held.generation.unwrap_or(highest), Some(held.backend)))
                        }
                        None if !native => Some((highest, Some(COMPATIBLE))),
                        None if initialized || status == SandboxStatus::Retired => None,
                        None => Some((highest, None)),
                    };
                    assert_eq!(
                        retained_route_target(runtime, high_water, native, initialized, status),
                        expected
                    );
                }
            }
        }
    }
}
