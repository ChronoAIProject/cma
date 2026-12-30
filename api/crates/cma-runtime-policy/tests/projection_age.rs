use std::time::{Duration, Instant};

use cma_runtime_policy::{
    Freshness, InstallResult, Projection, RegistryV1, Revision, RuntimePolicyReader,
    RuntimeSwitchKey, SnapshotCell, SnapshotVersion, ValidatedSnapshot,
};
use uuid::Uuid;

#[test]
fn projection_round_trip_retains_nanoseconds_through_duration_max() {
    let scope = RuntimeSwitchKey::OutboundMessages.spec().owner;
    let version = SnapshotVersion::v1(Uuid::from_u128(1), Revision::ZERO);
    let values = RegistryV1::defaults(scope);
    let snapshot =
        ValidatedSnapshot::from_effective(version.clone(), scope, values.clone()).unwrap();
    let projection = Projection {
        version,
        scope,
        values,
        digest: snapshot.digest().to_owned(),
        source_age_ms: u64::MAX,
        stale: false,
    };
    let now = Instant::now();
    let one_ns = Duration::from_nanos(1);
    let wire_age = Duration::new(18_446_744_073_709_551, 615_000_000);
    let round_trip_at_max = Duration::MAX - wire_age;

    for (round_trip, expected_age) in [
        (
            Duration::from_nanos(385_000_003),
            Duration::new(18_446_744_073_709_552, 3),
        ),
        (round_trip_at_max - one_ns, Duration::MAX - one_ns),
        (round_trip_at_max, Duration::MAX),
        (round_trip_at_max + one_ns, Duration::MAX),
    ] {
        let cell = SnapshotCell::platform(scope);
        assert_eq!(
            cell.install_projection(projection.clone(), now, round_trip),
            Ok(InstallResult::Installed)
        );
        let observed = cell.for_operation(now);
        assert_eq!(observed.source_age(), Some(expected_age));
        assert_eq!(observed.freshness(), Freshness::Stale);
        assert!(!observed.allows_new_outbound());
    }
}

#[test]
fn same_revision_refresh_requires_strictly_younger_age_even_at_saturation() {
    let scope = RuntimeSwitchKey::OutboundMessages.spec().owner;
    let version = SnapshotVersion::v1(Uuid::from_u128(1), Revision::ZERO);
    let snapshot =
        ValidatedSnapshot::from_effective(version, scope, RegistryV1::defaults(scope)).unwrap();
    let cell = SnapshotCell::platform(scope);
    let start = Instant::now();
    let one_ns = Duration::from_nanos(1);
    let now = start + one_ns;
    let younger = Duration::MAX - one_ns;
    assert_eq!(
        cell.install(snapshot.clone(), start, younger),
        Ok(InstallResult::Installed)
    );
    let saturated = cell.for_operation(now);
    assert_eq!(saturated.source_age(), Some(Duration::MAX));
    assert_eq!(
        cell.install(snapshot.clone(), now, Duration::MAX),
        Ok(InstallResult::Unchanged)
    );
    assert_eq!(
        cell.install(snapshot.clone(), now, younger),
        Ok(InstallResult::Refreshed)
    );
    assert_eq!(
        cell.install(snapshot, start, Duration::ZERO),
        Ok(InstallResult::Unchanged)
    );
    let current = cell.for_operation(now);
    assert_eq!(current.source_age(), Some(younger));
    assert_eq!(current.freshness(), Freshness::Stale);
    assert_eq!(saturated.source_age(), Some(Duration::MAX));
}
