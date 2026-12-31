use std::time::{Duration, Instant};

use cma_runtime_policy::{
    ContractError, FailurePolicy, Freshness, InstallResult, Projection, RegistryV1, Revision,
    RuntimePolicyReader, RuntimeSwitchKey, Scope, SnapshotCell, SnapshotVersion, SourceMode,
    SwitchValues, ValidatedSnapshot,
};
use serde::{
    de::value::{Error as ValueError, U32Deserializer},
    Deserialize,
};
use uuid::Uuid;

#[path = "boundary/registry_serde.rs"]
mod registry_serde;

const AUTHORITY_SCOPE: Scope = RuntimeSwitchKey::SandboxDetailTimings.spec().owner;
const CONSUMER_SCOPE: Scope = RuntimeSwitchKey::OutboundMessages.spec().owner;

fn snapshot(scope: Scope, epoch: u128, revision: i64, outbound: bool) -> ValidatedSnapshot {
    let mut values = RegistryV1::defaults(scope);
    values.insert(RuntimeSwitchKey::OutboundMessages, outbound);
    let version = SnapshotVersion::v1(Uuid::from_u128(epoch), Revision::new(revision).unwrap());
    ValidatedSnapshot::from_effective(version, scope, values).unwrap()
}

fn projection() -> Projection {
    let snapshot = snapshot(CONSUMER_SCOPE, 1, 1, true);
    Projection {
        version: snapshot.version().clone(),
        scope: snapshot.scope(),
        values: snapshot.values().clone(),
        digest: snapshot.digest().to_owned(),
        source_age_ms: 0,
        stale: false,
    }
}

#[test]
fn authority_age_saturates_and_elapsed_time_does_not_go_backwards() {
    let start = Instant::now();
    let observed_at = start + Duration::from_secs(1);
    let cell = SnapshotCell::platform(AUTHORITY_SCOPE);
    let initial_age = Duration::MAX - Duration::from_nanos(1);
    cell.install(
        snapshot(AUTHORITY_SCOPE, 1, 1, true),
        observed_at,
        initial_age,
    )
    .unwrap();

    for (now, age) in [
        (start, initial_age),
        (observed_at, initial_age),
        (observed_at + Duration::from_nanos(1), Duration::MAX),
        (observed_at + Duration::from_nanos(2), Duration::MAX),
    ] {
        let operation = cell.for_operation(now);
        assert_eq!(operation.source_age(), Some(age));
        assert_eq!(operation.freshness(), Freshness::Stale);
        assert!(!operation.allows_new_outbound());
    }

    let consumer = SnapshotCell::platform(CONSUMER_SCOPE);
    let mut incoming = projection();
    incoming.source_age_ms = u64::MAX;
    consumer
        .install_projection(incoming, start, Duration::MAX)
        .unwrap();
    assert_eq!(
        consumer.for_operation(start).source_age(),
        Some(Duration::MAX)
    );
}

#[test]
fn expiry_and_outbound_cutoff_use_the_exact_thirty_second_boundary() {
    let start = Instant::now();
    let authority = SnapshotCell::platform(AUTHORITY_SCOPE);
    authority
        .install(
            snapshot(AUTHORITY_SCOPE, 1, 1, true),
            start,
            Duration::from_secs(29),
        )
        .unwrap();

    let consumer = SnapshotCell::platform(CONSUMER_SCOPE);
    let mut incoming = projection();
    incoming.source_age_ms = 29_000;
    consumer
        .install_projection(incoming, start, Duration::ZERO)
        .unwrap();

    for (age, freshness, allowed) in [
        (Duration::new(29, 999_999_999), Freshness::Fresh, true),
        (Duration::from_secs(30), Freshness::Fresh, true),
        (Duration::new(30, 1), Freshness::Stale, false),
    ] {
        let now = start + (age - Duration::from_secs(29));
        for operation in [authority.for_operation(now), consumer.for_operation(now)] {
            assert_eq!(operation.source(), SourceMode::Platform);
            assert_eq!(operation.source_age(), Some(age));
            assert_eq!(operation.freshness(), freshness);
            assert_eq!(operation.allows_new_outbound(), allowed);
        }
    }

    let at_limit = start + Duration::from_secs(1);
    authority.mark_stale();
    let explicit_failure = authority.for_operation(at_limit);
    assert_eq!(explicit_failure.freshness(), Freshness::Stale);
    assert!(explicit_failure.allows_new_outbound());

    authority
        .install(
            snapshot(AUTHORITY_SCOPE, 1, 2, false),
            at_limit,
            Duration::ZERO,
        )
        .unwrap();
    let disabled = authority.for_operation(at_limit);
    assert_eq!(disabled.freshness(), Freshness::Fresh);
    assert!(!disabled.allows_new_outbound());
    assert!(explicit_failure.allows_new_outbound());

    let cold = SnapshotCell::platform(CONSUMER_SCOPE).for_operation(start);
    assert_eq!(cold.freshness(), Freshness::ColdFallback);
    assert_eq!(cold.source_age(), None);
    assert!(!cold.allows_new_outbound());
    assert_eq!(serde_json::to_string(&cold.source()).unwrap(), "\"platform\"");
    let environment =
        SnapshotCell::environment(CONSUMER_SCOPE, RegistryV1::defaults(CONSUMER_SCOPE)).unwrap();
    let configured = environment.for_operation(at_limit);
    assert_eq!(configured.source(), SourceMode::Environment);
    assert_eq!(
        serde_json::to_string(&configured.source()).unwrap(),
        "\"environment\""
    );
    assert_eq!(configured.source_age(), None);
    assert!(configured.allows_new_outbound());
}

#[test]
fn installation_refusals_keep_their_order_and_leave_the_authority_intact() {
    let start = Instant::now();
    let authority = SnapshotCell::platform(AUTHORITY_SCOPE);
    let environment =
        SnapshotCell::environment(AUTHORITY_SCOPE, RegistryV1::defaults(AUTHORITY_SCOPE)).unwrap();
    let other_scope = snapshot(CONSUMER_SCOPE, 1, 2, true);
    assert_eq!(
        environment.install(other_scope, start, Duration::ZERO),
        Err(ContractError::InvalidScope)
    );
    assert_eq!(
        environment.install(snapshot(AUTHORITY_SCOPE, 1, 2, true), start, Duration::ZERO),
        Err(ContractError::Environment)
    );

    let installed_at = start + Duration::from_secs(1);
    let current = snapshot(AUTHORITY_SCOPE, 1, 2, true);
    assert_eq!(
        authority.install(current.clone(), installed_at, Duration::ZERO),
        Ok(InstallResult::Installed)
    );

    for (incoming, error) in [
        (
            snapshot(CONSUMER_SCOPE, 2, 1, false),
            ContractError::InvalidScope,
        ),
        (
            snapshot(AUTHORITY_SCOPE, 2, 1, false),
            ContractError::EpochMismatch,
        ),
        (
            snapshot(AUTHORITY_SCOPE, 2, 3, true),
            ContractError::EpochMismatch,
        ),
        (
            snapshot(AUTHORITY_SCOPE, 1, 1, false),
            ContractError::OlderRevision,
        ),
        (
            snapshot(AUTHORITY_SCOPE, 1, 2, false),
            ContractError::RevisionMismatch,
        ),
    ] {
        assert_eq!(
            authority.install(incoming, start, Duration::ZERO),
            Err(error)
        );
        let operation = authority.for_operation(installed_at);
        assert_eq!(operation.version(), Some(current.version()));
        assert_eq!(operation.values(), current.values());
        assert_eq!(operation.source_age(), Some(Duration::ZERO));
        assert_eq!(operation.freshness(), Freshness::Fresh);
    }

    let newer = snapshot(AUTHORITY_SCOPE, 1, 3, false);
    assert_eq!(
        authority.install(newer.clone(), start, Duration::from_secs(31)),
        Ok(InstallResult::Installed)
    );
    let operation = authority.for_operation(installed_at);
    assert_eq!(operation.version(), Some(newer.version()));
    assert_eq!(operation.values(), newer.values());
    assert_eq!(operation.source_age(), Some(Duration::from_secs(32)));
    assert_eq!(operation.freshness(), Freshness::Stale);
}

#[test]
fn same_revision_refresh_requires_a_nonregressing_observation_and_strictly_newer_age() {
    let start = Instant::now();
    let observed_at = start + Duration::from_secs(2);
    let refresh_at = observed_at + Duration::from_secs(1);
    let consumer = SnapshotCell::platform(CONSUMER_SCOPE);
    let original = projection();
    let mut failed = original.clone();
    failed.stale = true;

    assert_eq!(
        consumer.install_projection(original.clone(), observed_at, Duration::from_secs(2)),
        Ok(InstallResult::Installed)
    );
    assert_eq!(
        consumer.install_projection(failed.clone(), start, Duration::ZERO),
        Ok(InstallResult::Unchanged)
    );
    assert_eq!(
        consumer.for_operation(observed_at).freshness(),
        Freshness::Fresh
    );
    assert_eq!(
        consumer.install_projection(failed.clone(), refresh_at, Duration::from_secs(3)),
        Ok(InstallResult::MarkedStale)
    );
    assert_eq!(
        consumer.install_projection(failed.clone(), refresh_at, Duration::from_secs(4)),
        Ok(InstallResult::Unchanged)
    );
    assert_eq!(
        consumer.install_projection(original.clone(), refresh_at, Duration::from_secs(3)),
        Ok(InstallResult::Unchanged)
    );
    let stale = consumer.for_operation(refresh_at);
    assert_eq!(stale.source_age(), Some(Duration::from_secs(3)));
    assert_eq!(stale.freshness(), Freshness::Stale);

    assert_eq!(
        consumer.install_projection(failed, refresh_at, Duration::from_secs(2)),
        Ok(InstallResult::Refreshed)
    );
    assert_eq!(
        consumer.for_operation(refresh_at).freshness(),
        Freshness::Stale
    );
    assert_eq!(
        consumer.install_projection(original.clone(), refresh_at, Duration::from_secs(1)),
        Ok(InstallResult::Refreshed)
    );
    let fresh = consumer.for_operation(refresh_at);
    assert_eq!(fresh.version(), Some(&original.version));
    assert_eq!(fresh.values(), &original.values);
    assert_eq!(fresh.source_age(), Some(Duration::from_secs(1)));
    assert_eq!(fresh.freshness(), Freshness::Fresh);
    assert_eq!(stale.freshness(), Freshness::Stale);

    let environment = SnapshotCell::environment(CONSUMER_SCOPE, original.values.clone()).unwrap();
    let mut corrupt = original;
    corrupt.digest.clear();
    assert_eq!(
        environment.install_projection(corrupt, start, Duration::ZERO),
        Err(ContractError::DigestMismatch)
    );
}

#[test]
fn a_younger_stale_observation_replaces_fresh_authority_age() {
    let start = Instant::now();
    let now = start + Duration::from_secs(1);
    let original = projection();
    let mut younger = original.clone();
    younger.stale = true;

    for (observed_at, age) in [
        (start, Duration::from_secs(3)),
        (now, Duration::from_secs(4)),
    ] {
        let consumer = SnapshotCell::platform(CONSUMER_SCOPE);
        consumer
            .install_projection(original.clone(), observed_at, age)
            .unwrap();
        let before = consumer.for_operation(now);
        assert_eq!(
            consumer.install_projection(younger.clone(), now, Duration::from_secs(3)),
            Ok(InstallResult::Refreshed)
        );
        let after = consumer.for_operation(now);
        assert_eq!(after.source_age(), Some(Duration::from_secs(3)));
        assert_eq!(after.freshness(), Freshness::Stale);
        assert_eq!(after.version(), Some(&original.version));
        assert_eq!(after.values(), &original.values);
        assert!(after.allows_new_outbound());
        assert_eq!(
            consumer.for_operation(start).source_age(),
            Some(Duration::from_secs(3))
        );
        assert_eq!(before.source_age(), Some(Duration::from_secs(4)));
        assert_eq!(before.freshness(), Freshness::Fresh);
    }
}

#[test]
fn read_failure_compares_the_authority_timestamp_and_includes_equality() {
    let start = Instant::now();
    let authority_at = start + Duration::from_secs(1);
    let observed_at = start + Duration::from_secs(3);
    let cell = SnapshotCell::platform(AUTHORITY_SCOPE);
    cell.mark_stale_since(start);
    assert_eq!(
        cell.for_operation(start).freshness(),
        Freshness::ColdFallback
    );
    let snapshot = snapshot(AUTHORITY_SCOPE, 1, 1, true);
    cell.install(snapshot.clone(), observed_at, Duration::from_secs(2))
        .unwrap();

    cell.mark_stale_since(authority_at - Duration::from_nanos(1));
    let fresh = cell.for_operation(observed_at);
    assert_eq!(fresh.freshness(), Freshness::Fresh);
    cell.mark_stale_since(authority_at);
    let stale_at_tie = cell.for_operation(observed_at);
    assert_eq!(stale_at_tie.freshness(), Freshness::Stale);
    assert_eq!(stale_at_tie.version(), Some(snapshot.version()));
    assert_eq!(stale_at_tie.values(), snapshot.values());
    assert_eq!(stale_at_tie.source_age(), Some(Duration::from_secs(2)));
    assert_eq!(fresh.freshness(), Freshness::Fresh);

    let later_cell = SnapshotCell::platform(AUTHORITY_SCOPE);
    later_cell
        .install(snapshot.clone(), observed_at, Duration::from_secs(2))
        .unwrap();
    later_cell.mark_stale_since(authority_at + Duration::from_nanos(1));
    let stale_after = later_cell.for_operation(observed_at);
    assert_eq!(stale_after.freshness(), Freshness::Stale);
    assert_eq!(stale_after.version(), Some(snapshot.version()));
    assert_eq!(stale_after.values(), snapshot.values());
    assert_eq!(stale_after.source_age(), Some(Duration::from_secs(2)));
}

#[test]
fn marked_stale_retains_observed_at_and_environment_or_projection_cutoffs_hold() {
    let start = Instant::now();
    let initial_at = start + Duration::from_secs(10);
    let mid_at = start + Duration::from_secs(12);
    let stale_at = start + Duration::from_secs(15);
    let consumer = SnapshotCell::platform(CONSUMER_SCOPE);
    let fresh_proj = projection();
    let mut stale_proj = fresh_proj.clone();
    stale_proj.stale = true;

    assert_eq!(
        consumer.install_projection(fresh_proj.clone(), initial_at, Duration::from_secs(10)),
        Ok(InstallResult::Installed)
    );
    let before = consumer.for_operation(initial_at);
    assert_eq!(before.freshness(), Freshness::Fresh);
    assert_eq!(before.source_age(), Some(Duration::from_secs(10)));

    // Equal-authority stale arrival marks stale while keeping observed_at = initial_at.
    assert_eq!(
        consumer.install_projection(stale_proj.clone(), stale_at, Duration::from_secs(15)),
        Ok(InstallResult::MarkedStale)
    );
    let marked = consumer.for_operation(stale_at);
    assert_eq!(marked.freshness(), Freshness::Stale);
    assert_eq!(marked.source_age(), Some(Duration::from_secs(15)));
    assert_eq!(before.freshness(), Freshness::Fresh);

    // Because MarkedStale preserved observed_at = initial_at (not stale_at), an
    // observation at mid_at (initial_at < mid_at < stale_at) still refreshes.
    assert_eq!(
        consumer.install_projection(fresh_proj.clone(), mid_at, Duration::from_secs(10)),
        Ok(InstallResult::Refreshed)
    );
    let after_mid = consumer.for_operation(mid_at);
    assert_eq!(after_mid.freshness(), Freshness::Fresh);
    assert_eq!(after_mid.source_age(), Some(Duration::from_secs(10)));

    // Move observed_at forward to stale_at with authority_at = start + 10s.
    assert_eq!(
        consumer.install_projection(stale_proj, stale_at, Duration::from_secs(5)),
        Ok(InstallResult::Refreshed)
    );
    assert_eq!(
        consumer.for_operation(stale_at).source_age(),
        Some(Duration::from_secs(5))
    );

    // A regressing observation timestamp on the same revision is ignored even with
    // a strictly younger authority timestamp (mid_at = start + 12s > start + 10s).
    assert_eq!(
        consumer.install_projection(fresh_proj, mid_at, Duration::ZERO),
        Ok(InstallResult::Unchanged)
    );
    let after_regress = consumer.for_operation(stale_at);
    assert_eq!(after_regress.freshness(), Freshness::Stale);
    assert_eq!(after_regress.source_age(), Some(Duration::from_secs(5)));

    // A strictly higher revision installs even when its observation timestamp is
    // earlier than current.observed_at and the incoming projection is stale.
    let higher_snapshot = snapshot(CONSUMER_SCOPE, 1, 2, false);
    let higher_stale = Projection {
        version: higher_snapshot.version().clone(),
        scope: higher_snapshot.scope(),
        values: higher_snapshot.values().clone(),
        digest: higher_snapshot.digest().to_owned(),
        source_age_ms: 0,
        stale: true,
    };
    assert_eq!(
        consumer.install_projection(higher_stale.clone(), start, Duration::ZERO),
        Ok(InstallResult::Installed)
    );
    let after_higher = consumer.for_operation(stale_at);
    assert_eq!(after_higher.version(), Some(&higher_stale.version));
    assert_eq!(after_higher.values(), &higher_stale.values);
    assert_eq!(after_higher.source_age(), Some(Duration::from_secs(15)));
    assert_eq!(after_higher.freshness(), Freshness::Stale);
    assert!(!after_higher.allows_new_outbound());

    // Disabled environment policy denies outbound and ignores stale markers.
    let mut disabled_values = RegistryV1::defaults(CONSUMER_SCOPE);
    disabled_values.insert(RuntimeSwitchKey::OutboundMessages, false);
    let env_cell = SnapshotCell::environment(CONSUMER_SCOPE, disabled_values).unwrap();
    env_cell.mark_stale();
    env_cell.mark_stale_since(start + Duration::from_secs(60));
    let env_op = env_cell.for_operation(start + Duration::from_secs(60));
    assert_eq!(env_op.source(), SourceMode::Environment);
    assert_eq!(env_op.freshness(), Freshness::Environment);
    assert_eq!(env_op.source_age(), None);
    assert!(!env_op.allows_new_outbound());

    // Exact 30-second round-trip cutoff in install_projection: 0ns stays fresh, 1ns expires.
    let mut at_thirty = projection();
    at_thirty.source_age_ms = 30_000;
    let exact_cell = SnapshotCell::platform(CONSUMER_SCOPE);
    exact_cell
        .install_projection(at_thirty.clone(), start, Duration::ZERO)
        .unwrap();
    let op_limit = exact_cell.for_operation(start);
    assert_eq!(op_limit.source_age(), Some(Duration::from_secs(30)));
    assert_eq!(op_limit.freshness(), Freshness::Fresh);
    assert!(op_limit.allows_new_outbound());

    let past_cell = SnapshotCell::platform(CONSUMER_SCOPE);
    past_cell
        .install_projection(at_thirty, start, Duration::from_nanos(1))
        .unwrap();
    let op_past = past_cell.for_operation(start);
    assert_eq!(op_past.source_age(), Some(Duration::new(30, 1)));
    assert_eq!(op_past.freshness(), Freshness::Stale);
    assert!(!op_past.allows_new_outbound());
}

#[test]
fn unrepresentably_old_observations_can_still_be_marked_stale() {
    let now = Instant::now();
    let original = projection();
    let mut failed = original.clone();
    failed.stale = true;

    for (report_failure, expected) in [
        (false, InstallResult::MarkedStale),
        (true, InstallResult::Unchanged),
    ] {
        let consumer = SnapshotCell::platform(CONSUMER_SCOPE);
        consumer
            .install_projection(original.clone(), now, Duration::MAX)
            .unwrap();
        assert_eq!(consumer.for_operation(now).freshness(), Freshness::Stale);
        if report_failure {
            consumer.mark_stale_since(now);
        }
        assert_eq!(
            consumer.install_projection(failed.clone(), now, Duration::MAX),
            Ok(expected)
        );
        let operation = consumer.for_operation(now);
        assert_eq!(operation.source_age(), Some(Duration::MAX));
        assert_eq!(operation.version(), Some(&original.version));
    }
}

#[test]
fn revision_limits_and_canonical_decimal() {
    assert_eq!(Revision::new(i64::MIN), None);
    assert_eq!(Revision::new(-1), None);
    assert_eq!(Revision::new(0), Some(Revision::ZERO));
    assert_eq!(Revision::ZERO.next().unwrap().get(), 1);
    let last = Revision::new(i64::MAX).unwrap();
    assert_eq!(Revision::new(i64::MAX - 1).unwrap().next(), Some(last));
    assert_eq!(last.next(), None);
    assert_eq!(last.to_string(), "9223372036854775807");
    assert_eq!(format!("{:04}", Revision::ZERO), "0000");
    assert_eq!(format!("{:+}", Revision::ZERO), "+0");
    assert_eq!(
        serde_json::to_string(&last).unwrap(),
        r#""9223372036854775807""#
    );
    assert_eq!(
        serde_json::from_str::<Revision>(r#""0""#).unwrap(),
        Revision::ZERO
    );
    assert_eq!(
        serde_json::from_str::<Revision>(r#""9223372036854775807""#).unwrap(),
        last
    );
    for bad in [
        "",
        "01",
        "00",
        "-0",
        "+1",
        "1 ",
        " 1",
        "1a",
        "9223372036854775808",
        "10000000000000000000",
    ] {
        let encoded = serde_json::to_string(bad).unwrap();
        assert!(serde_json::from_str::<Revision>(&encoded).is_err(), "{bad}");
    }
    assert!(serde_json::from_str::<Revision>("0").is_err());
    assert_eq!(
        serde_json::from_str::<Revision>(r#""01""#)
            .unwrap_err()
            .to_string(),
        "revision must be a canonical non-negative signed 64-bit decimal string"
    );
}

#[test]
fn registry_membership_and_retired_visibility() {
    let retired = RuntimeSwitchKey::RetiredContextRetry;
    let outbound = RuntimeSwitchKey::OutboundMessages;
    let local = RuntimeSwitchKey::SandboxDetailTimings;
    assert!(AUTHORITY_SCOPE.includes(local));
    assert!(AUTHORITY_SCOPE.includes(outbound));
    assert!(!CONSUMER_SCOPE.includes(local));
    assert!(CONSUMER_SCOPE.includes(outbound));
    assert!(CONSUMER_SCOPE.includes(retired));
    assert!(!retired.active());
    assert!(outbound.active());
    assert!(local.active());
    assert_eq!(local.spec().owner, AUTHORITY_SCOPE);
    assert_eq!(outbound.spec().owner, CONSUMER_SCOPE);
    assert!(outbound.spec().default);
    assert_eq!(
        outbound.spec().name,
        "CMAEG_OUTBOUND_MESSAGES_WRITES_ENABLED"
    );
    assert_eq!(retired.spec().owner, CONSUMER_SCOPE);
    assert!(!retired.spec().default);
    assert!(RegistryV1::defaults(AUTHORITY_SCOPE).get(local).unwrap());
    assert_eq!(RegistryV1::keys(AUTHORITY_SCOPE).count(), 12);
    let authority =
        SnapshotCell::environment(AUTHORITY_SCOPE, RegistryV1::defaults(AUTHORITY_SCOPE)).unwrap();
    let environment = authority.for_operation(Instant::now());
    assert_eq!(environment.version(), None);
    assert_eq!(environment.source(), SourceMode::Environment);
    assert_eq!(environment.freshness(), Freshness::Environment);
    assert_eq!(environment.source_age(), None);
    assert_eq!(environment.enabled(local), Some(true));
    assert!(authority.event_gateway_projection(Instant::now()).is_none());
    assert_eq!(
        RegistryV1::keys(CONSUMER_SCOPE).collect::<Vec<_>>(),
        [RuntimeSwitchKey::GatewayContextDiagnostics, outbound]
    );
    let mut values = RegistryV1::defaults(CONSUMER_SCOPE);
    assert_eq!(values.get(outbound), Some(true));
    assert_eq!(values.get(local), None);
    assert_eq!(values.require_complete(CONSUMER_SCOPE), Ok(()));
    values.remove(outbound);
    values.insert(local, true);
    assert_eq!(
        values.require_complete(CONSUMER_SCOPE),
        Err(ContractError::InvalidScope)
    );
    assert!(SnapshotCell::environment(CONSUMER_SCOPE, values).is_err());

    let mut version = SnapshotVersion::v1(Uuid::from_u128(1), Revision::ZERO);
    // Compatibility identifier for persisted documents with the retry key.
    version.defaults_hash =
        "e3e79156e34322e63373d6640440660acaf3983ee4d2af673582d6052c35b5b0".into();
    let mut overrides = cma_runtime_policy::SwitchValues::default();
    let missing = ValidatedSnapshot::from_overrides(version.clone(), &overrides).unwrap();
    assert_eq!(missing.values().get(retired), Some(false));
    assert!(overrides.is_empty());
    let empty = serde_json::from_str::<cma_runtime_policy::SwitchValues>("{}").unwrap();
    assert_eq!(empty, overrides);
    overrides.insert(retired, true);
    overrides.insert(outbound, false);
    let current = SnapshotVersion::v1(Uuid::from_u128(1), Revision::ZERO);
    assert_eq!(
        ValidatedSnapshot::from_overrides(current.clone(), &Default::default())
            .unwrap()
            .values()
            .get(retired),
        None
    );
    assert_eq!(
        ValidatedSnapshot::from_overrides(current, &overrides),
        Err(ContractError::InvalidScope)
    );
    let stored = ValidatedSnapshot::from_overrides(version.clone(), &overrides).unwrap();
    let cell = SnapshotCell::platform(AUTHORITY_SCOPE);
    let now = Instant::now();
    cell.install(stored, now, Duration::ZERO).unwrap();
    let policy = cell.for_operation(now);
    assert_eq!(policy.enabled(retired), None);
    assert_eq!(policy.values().get(retired), Some(true));
    assert_eq!(policy.enabled(outbound), Some(false));
    assert_eq!(policy.version(), Some(&version));
    let wire = cell.event_gateway_projection(now).unwrap();
    assert_eq!(wire.values.get(retired), Some(true));
    assert_eq!(wire.values.get(local), None);
    assert_eq!(wire.values.get(outbound), Some(false));
    assert_eq!(
        ValidatedSnapshot::from_effective(
            version,
            CONSUMER_SCOPE,
            RegistryV1::defaults(CONSUMER_SCOPE),
        ),
        Err(ContractError::InvalidScope)
    );
    let collected: cma_runtime_policy::SwitchValues =
        [(outbound, false), (local, true), (outbound, true)]
            .into_iter()
            .collect();
    assert_eq!(
        collected.iter().collect::<Vec<_>>(),
        [(local, true), (outbound, true)]
    );
    assert_eq!(local.partial_cmp(&outbound), Some(std::cmp::Ordering::Less));
    assert_eq!(outbound.cmp(&local), std::cmp::Ordering::Greater);
    assert!(
        serde_json::from_str::<cma_runtime_policy::SwitchValues>("[]")
            .unwrap_err()
            .to_string()
            .contains("an object of distinct registered boolean switches")
    );
    let duplicate = concat!(
        r#"{"CMAEG_OUTBOUND_MESSAGES_WRITES_ENABLED":true,"#,
        r#""CMAEG_OUTBOUND_MESSAGES_WRITES_ENABLED":false}"#,
    );
    let error = serde_json::from_str::<cma_runtime_policy::SwitchValues>(duplicate).unwrap_err();
    assert!(error.to_string().starts_with("duplicate switch"));
}

#[test]
fn projection_validation_preserves_error_order_and_identity() {
    let cell = SnapshotCell::platform(CONSUMER_SCOPE);
    let now = Instant::now();
    let cold = cell.for_operation(now);
    assert_eq!(cold.version(), None);
    assert_eq!(cold.values(), &RegistryV1::defaults(CONSUMER_SCOPE));
    assert_eq!(cold.freshness(), Freshness::ColdFallback);
    assert_eq!(cold.source_age(), None);
    let good = projection();
    assert_eq!(good.version.document_schema_version, 1);
    assert_eq!(good.version.registry_version, 1);
    assert_eq!(good.version.epoch, Uuid::from_u128(1));
    assert_eq!(good.version.revision, Revision::new(1).unwrap());
    assert_eq!(
        good.version.defaults_hash,
        "2f5b8d1934ccdbd80586c4a401f21e33bddd79b36952987c8b70e4df119b114f"
    );
    let mut retained = good.version.clone();
    retained.defaults_hash =
        "e3e79156e34322e63373d6640440660acaf3983ee4d2af673582d6052c35b5b0".into();
    assert_eq!(good.version.validate(), Ok(()));
    assert_eq!(retained.validate(), Ok(()));
    cell.install_projection(good.clone(), now, Duration::ZERO)
        .unwrap();
    let before = cell.for_operation(now);
    assert_eq!(before.source(), SourceMode::Platform);
    assert_eq!(before.version(), Some(&good.version));
    assert_eq!(before.values(), &good.values);
    assert_eq!(before.source_age(), Some(Duration::ZERO));
    assert_eq!(before.freshness(), Freshness::Fresh);
    let current_defaults = good.version.defaults_hash.as_str();
    let retained_defaults = retained.defaults_hash.as_str();
    let padded_defaults = format!("{current_defaults} ");
    for (epoch, schema, registry, defaults) in [
        (Uuid::nil(), 1, 1, current_defaults),
        (good.version.epoch, 0, 1, current_defaults),
        (good.version.epoch, 2, 1, current_defaults),
        (good.version.epoch, 1, 0, current_defaults),
        (good.version.epoch, 1, 2, current_defaults),
        (good.version.epoch, 2, 1, retained_defaults),
        (good.version.epoch, 1, 2, retained_defaults),
        (good.version.epoch, 1, 1, padded_defaults.as_str()),
    ] {
        let mut invalid = good.clone();
        invalid.version.epoch = epoch;
        invalid.version.document_schema_version = schema;
        invalid.version.registry_version = registry;
        invalid.version.defaults_hash = defaults.into();
        invalid.values.remove(RuntimeSwitchKey::OutboundMessages);
        invalid.digest.clear();
        assert_eq!(invalid.version.validate(), Err(ContractError::Incompatible));
        assert_eq!(
            cell.install_projection(invalid.clone(), now, Duration::ZERO),
            Err(ContractError::Incompatible)
        );
        invalid.scope = AUTHORITY_SCOPE;
        assert_eq!(
            cell.install_projection(invalid, now, Duration::ZERO),
            Err(ContractError::InvalidScope)
        );
    }
    let mut incorrect = good.clone();
    incorrect
        .values
        .insert(RuntimeSwitchKey::OutboundMessages, false);
    assert_eq!(
        cell.install_projection(incorrect, now, Duration::ZERO),
        Err(ContractError::DigestMismatch)
    );
    let mut altered = good.clone();
    altered.digest.clear();
    assert_eq!(
        cell.install_projection(altered.clone(), now, Duration::ZERO),
        Err(ContractError::DigestMismatch)
    );
    altered.values.remove(RuntimeSwitchKey::OutboundMessages);
    assert_eq!(
        cell.install_projection(altered, now, Duration::ZERO),
        Err(ContractError::InvalidScope)
    );
    let after = cell.for_operation(now);
    assert!(std::ptr::eq(before.values(), after.values()));
    assert!(std::ptr::eq(
        before.version().unwrap(),
        after.version().unwrap()
    ));
    assert_eq!(after.source_age(), Some(Duration::ZERO));
    assert_eq!(after.freshness(), Freshness::Fresh);
    assert_eq!(after.values(), &good.values);
    assert_eq!(after.version(), Some(&good.version));
    assert!(cell.event_gateway_projection(now).is_none());
}

#[test]
fn projection_age_rounds_up_and_saturates() {
    let now = Instant::now();
    for (age, milliseconds) in [
        (Duration::ZERO, 0),
        (Duration::from_nanos(1), 1),
        (Duration::from_nanos(999_999), 1),
        (Duration::from_millis(1), 1),
        (Duration::from_nanos(1_000_001), 2),
        (Duration::from_millis(u64::MAX - 1), u64::MAX - 1),
        (
            Duration::from_millis(u64::MAX - 1) + Duration::from_nanos(1),
            u64::MAX,
        ),
        (Duration::from_millis(u64::MAX), u64::MAX),
        (
            Duration::from_millis(u64::MAX) + Duration::from_nanos(1),
            u64::MAX,
        ),
        (Duration::MAX, u64::MAX),
    ] {
        let cell = SnapshotCell::platform(AUTHORITY_SCOPE);
        assert!(cell.event_gateway_projection(now).is_none());
        cell.install(snapshot(AUTHORITY_SCOPE, 1, 1, true), now, age)
            .unwrap();
        let projected = cell.event_gateway_projection(now).unwrap();
        assert_eq!(projected.source_age_ms, milliseconds);
        assert_eq!(projected.stale, age > Duration::from_secs(30));
        assert_eq!(projected.scope, CONSUMER_SCOPE);
        assert_eq!(projected.values, RegistryV1::defaults(CONSUMER_SCOPE));
    }
}

#[test]
fn snapshot_digests_preserve_registry_scope_and_retained_values() {
    const CURRENT: &str = "2f5b8d1934ccdbd80586c4a401f21e33bddd79b36952987c8b70e4df119b114f";
    const RETAINED: &str = "e3e79156e34322e63373d6640440660acaf3983ee4d2af673582d6052c35b5b0";
    let now = Instant::now();
    let retired = RuntimeSwitchKey::RetiredContextRetry;
    assert_eq!(RegistryV1::defaults_hash(), CURRENT);

    for (registry, override_value, stored_value, authority_digest, consumer_digest) in [
        (
            CURRENT,
            None,
            None,
            "8b1b696c33cd30bc97019194bdb1a05f8955c3b68b5007cda6f383dd7487d5fa",
            "262042aeeee82f3469a49c28bd0800b981b0a049d4c8b672690027f46d722775",
        ),
        (
            RETAINED,
            None,
            Some(false),
            "bab4120cb93220cf05aaf972eef0a6396a5d6bd70e0fa228e7569de2d06b0714",
            "bbf808736b04951470fab29034f0a4e5a5bc6f95f6509b670efb84df514efa6d",
        ),
        (
            RETAINED,
            Some(true),
            Some(true),
            "5ba0a1a15c7163d1ac551c4e8b331671f2083a2f98e1ab9a29ae749a533b6f32",
            "20be9bdfcef50d6c73e22d6a7884382318c9bfbcc747f34cf0520c4214f61da5",
        ),
    ] {
        let mut overrides = SwitchValues::default();
        if let Some(value) = override_value {
            overrides.insert(retired, value);
        }
        let mut version = SnapshotVersion::v1(Uuid::from_u128(1), Revision::ZERO);
        version.defaults_hash = registry.into();
        let stored = ValidatedSnapshot::from_overrides(version.clone(), &overrides).unwrap();
        assert_eq!(stored.digest(), authority_digest);
        assert_eq!(stored.values().get(retired), stored_value);

        let mut later_version = version.clone();
        later_version.epoch = Uuid::from_u128(2);
        later_version.revision = Revision::new(4).unwrap();
        let later = ValidatedSnapshot::from_overrides(later_version, &overrides).unwrap();
        assert_eq!(later.digest(), authority_digest);

        let authority = SnapshotCell::platform(AUTHORITY_SCOPE);
        assert_eq!(
            authority.install(stored, now, Duration::ZERO),
            Ok(InstallResult::Installed)
        );
        let fresh = authority.event_gateway_projection(now).unwrap();
        assert_eq!(fresh.version, version);
        assert_eq!(fresh.digest, consumer_digest);
        assert_eq!(fresh.values.get(retired), stored_value);
        assert_eq!(fresh.source_age_ms, 0);
        assert!(!fresh.stale);

        authority.mark_stale();
        let failed = authority
            .event_gateway_projection(now + Duration::from_nanos(1))
            .unwrap();
        assert_eq!(failed.digest, consumer_digest);
        assert_eq!(failed.values, fresh.values);
        assert_eq!(failed.source_age_ms, 1);
        assert!(failed.stale);
        let consumer = SnapshotCell::platform(CONSUMER_SCOPE);
        assert_eq!(
            consumer.install_projection(failed, now, Duration::ZERO),
            Ok(InstallResult::Installed)
        );
        let capture = consumer.for_operation(now);
        assert_eq!(capture.version(), Some(&version));
        assert_eq!(capture.values().get(retired), stored_value);
        assert_eq!(capture.enabled(retired), None);
        assert_eq!(capture.source_age(), Some(Duration::from_millis(1)));
        assert_eq!(capture.freshness(), Freshness::Stale);
        assert!(capture.allows_new_outbound());
    }
}

#[test]
fn a_valid_retry_with_a_different_retained_bit_conflicts_at_the_same_revision() {
    let now = Instant::now();
    let retired = RuntimeSwitchKey::RetiredContextRetry;
    let mut version = SnapshotVersion::v1(Uuid::from_u128(1), Revision::ZERO);
    version.defaults_hash =
        "e3e79156e34322e63373d6640440660acaf3983ee4d2af673582d6052c35b5b0".into();
    let with_retry = |enabled| {
        let overrides = [(retired, enabled)].into_iter().collect();
        let snapshot = ValidatedSnapshot::from_overrides(version.clone(), &overrides).unwrap();
        let authority = SnapshotCell::platform(AUTHORITY_SCOPE);
        authority.install(snapshot, now, Duration::ZERO).unwrap();
        authority.event_gateway_projection(now).unwrap()
    };
    let original = with_retry(false);
    let conflicting = with_retry(true);
    let consumer = SnapshotCell::platform(CONSUMER_SCOPE);
    assert_eq!(
        consumer.install_projection(original, now, Duration::from_secs(2)),
        Ok(InstallResult::Installed)
    );
    let before = consumer.for_operation(now);
    assert_eq!(
        consumer.install_projection(conflicting, now, Duration::ZERO),
        Err(ContractError::RevisionMismatch)
    );
    let after = consumer.for_operation(now);
    assert_eq!(after.version(), Some(&version));
    assert_eq!(after.values().get(retired), Some(false));
    assert_eq!(after.enabled(retired), None);
    assert_eq!(after.source_age(), Some(Duration::from_secs(2)));
    assert_eq!(after.freshness(), Freshness::Fresh);
    assert!(std::ptr::eq(before.values(), after.values()));
}

#[test]
fn registry_wire_names_match_the_catalog() {
    let scopes = [
        (Scope::AgentManager, "agent_manager"),
        (Scope::EventGateway, "event_gateway"),
    ];
    for (index, (scope, tag)) in (0u32..).zip(scopes) {
        let literal = format!(r#""{tag}""#);
        assert_eq!(scope as u32, index);
        assert_eq!(serde_json::to_string(&scope).unwrap(), literal);
        assert_eq!(serde_json::from_str::<Scope>(&literal).unwrap(), scope);
        assert_eq!(
            Scope::deserialize(U32Deserializer::<ValueError>::new(index)).unwrap(),
            scope
        );
    }
    assert!(Scope::deserialize(U32Deserializer::<ValueError>::new(2)).is_err());
    let catalog = [
        (
            RuntimeSwitchKey::ActivityReadSampling,
            "CHRONO_ACTIVITY_OPERATIONAL_READ_SAMPLING_ENABLED",
        ),
        (
            RuntimeSwitchKey::AgentFileReadTimings,
            "CHRONO_AGENT_FILE_READ_TIMINGS_ENABLED",
        ),
        (
            RuntimeSwitchKey::ManagerContextDiagnostics,
            "CHRONO_CMAEG_CONTEXT_DIAGNOSTICS_ENABLED",
        ),
        (
            RuntimeSwitchKey::ObservationOpenTrace,
            "CHRONO_OBSERVATION_OPEN_TRACE_ENABLED",
        ),
        (
            RuntimeSwitchKey::ReadFrameBudget,
            "CHRONO_READ_FRAME_BUDGET_ENABLED",
        ),
        (
            RuntimeSwitchKey::SandboxAgentProjection,
            "CHRONO_SANDBOX_AGENT_PROJECTION_ENABLED",
        ),
        (
            RuntimeSwitchKey::SandboxBindingHoldMetrics,
            "CHRONO_SANDBOX_BINDING_HOLD_METRICS_ENABLED",
        ),
        (
            RuntimeSwitchKey::SandboxDetailEnrichmentConcurrent,
            "CHRONO_SANDBOX_DETAIL_ENRICHMENT_CONCURRENT_ENABLED",
        ),
        (
            RuntimeSwitchKey::SandboxDetailTimings,
            "CHRONO_SANDBOX_DETAIL_TIMINGS_ENABLED",
        ),
        (
            RuntimeSwitchKey::SilentSignIn,
            "CHRONO_SILENT_SIGN_IN_ENABLED",
        ),
        (
            RuntimeSwitchKey::GatewayContextDiagnostics,
            "CMAEG_CONTEXT_DIAGNOSTICS_ENABLED",
        ),
        (
            RuntimeSwitchKey::OutboundMessages,
            "CMAEG_OUTBOUND_MESSAGES_WRITES_ENABLED",
        ),
        (
            RuntimeSwitchKey::RetiredContextRetry,
            "CMAEG_CONTEXT_RETRY_ENABLED",
        ),
    ];
    let all_keys = RuntimeSwitchKey::ALL
        .into_iter()
        .chain([RuntimeSwitchKey::RetiredContextRetry]);
    assert!(catalog.iter().map(|&(key, _)| key).eq(all_keys));
    for (index, (key, name)) in (0u32..).zip(catalog) {
        assert_eq!(key as u32, index);
        assert_eq!(key.active(), index < 12);
        assert!(scopes[0].0.includes(key));
        assert_eq!(scopes[1].0.includes(key), index >= 10);
        assert_eq!(key.spec().name, name);
        let literal = format!(r#""{name}""#);
        assert_eq!(serde_json::to_string(&key).unwrap(), literal);
        assert_eq!(
            serde_json::from_str::<RuntimeSwitchKey>(&literal).unwrap(),
            key
        );
        assert_eq!(
            RuntimeSwitchKey::deserialize(U32Deserializer::<ValueError>::new(index)).unwrap(),
            key
        );
    }
    assert!(RuntimeSwitchKey::deserialize(U32Deserializer::<ValueError>::new(13)).is_err());
    registry_serde::assert_enum_contract(
        "Scope",
        "enum Scope",
        &scopes,
        2,
        "variant index 0 <= i < 2",
        "event_gateway ",
    );
    registry_serde::assert_enum_contract(
        "RuntimeSwitchKey",
        "enum RuntimeSwitchKey",
        &catalog,
        13,
        "variant index 0 <= i < 13",
        "CMAEG_CONTEXT_RETRY_ENABLED ",
    );
    for invalid in [
        "null",
        r#""unknown""#,
        r#""AgentManager""#,
        r#""eventGateway""#,
    ] {
        assert!(serde_json::from_str::<Scope>(invalid).is_err());
    }
    for invalid in [
        "null",
        r#""unknown""#,
        r#""RetiredContextRetry""#,
        r#""CMAEG_CONTEXT_RETRY_ENABLED ""#,
    ] {
        assert!(serde_json::from_str::<RuntimeSwitchKey>(invalid).is_err());
    }
    for (policy, literal) in [
        (FailurePolicy::HoldLastValid, r#""hold_last_valid""#),
        (FailurePolicy::DenyNewWhenStale, r#""deny_new_when_stale""#),
    ] {
        assert_eq!(serde_json::to_string(&policy).unwrap(), literal);
    }
}
