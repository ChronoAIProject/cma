//! Tests for Warm Pool v2 administration, reconciliation, and controller scheduling.
mod admin_tests;
mod bridge_integration_tests;
mod custody_tests;
mod dispatch_tests;
mod failpoint_tests;
mod fake_admin;
mod fake_permits;
mod fake_store;
mod fakes;
mod metrics_tests;
mod reconciler_tests;
mod release_controller_tests;
mod scheduler_tests;
mod selectable_pool_tests;
mod startup_tests;
mod terminating_template_tests;
mod wake_tests;

use layer2_core::warm_pool::WarmPoolLane;

/// A fixed epoch-millisecond instant for deterministic controller passes.
const NOW: i64 = 1_775_000_000_000;

fn lane_buckets() -> Vec<u16> {
    WarmPoolLane::ALL
        .into_iter()
        .map(WarmPoolLane::shard_id)
        .collect()
}

fn operator() -> layer2_core::Caller {
    layer2_core::Caller::new(
        layer2_core::SubjectId("operator".into()),
        layer2_core::Authorization::new([layer2_core::Capability::ConfigurePlatform]),
    )
}

pub(crate) fn test_pool_configuration(
    image: &str,
) -> layer3_adapter::agent_sandbox::NativePoolConfiguration {
    fakes::configuration(fakes::spec(image, 1_000, 4_096))
}
