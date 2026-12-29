use std::time::{Duration, Instant};

use uuid::Uuid;

use super::*;

fn version(revision: i64) -> SnapshotVersion {
    SnapshotVersion::v1(Uuid::from_u128(1), Revision::new(revision).unwrap())
}

fn snapshot(revision: i64, overrides: &SwitchValues) -> ValidatedSnapshot {
    ValidatedSnapshot::from_overrides(version(revision), overrides).unwrap()
}

#[test]
fn registry_defaults_match_current_behavior_and_resolve_each_omitted_override() {
    let defaults = RegistryV1::defaults(Scope::AgentManager);
    assert_eq!(defaults.iter().count(), 12);
    assert_eq!(
        defaults
            .iter()
            .filter(|&(_, value)| value)
            .map(|(key, _)| key)
            .collect::<Vec<_>>(),
        [
            RuntimeSwitchKey::SandboxDetailTimings,
            RuntimeSwitchKey::OutboundMessages,
        ]
    );
    assert_eq!(RegistryV1::keys(Scope::EventGateway).count(), 2);
    assert_eq!(RegistryV1::defaults_hash().len(), 64);
    for key in RuntimeSwitchKey::ALL {
        let mut overrides: SwitchValues =
            defaults.iter().map(|(key, value)| (key, !value)).collect();
        overrides.remove(key);
        let resolved = snapshot(1, &overrides);
        assert_eq!(resolved.values().get(key), Some(key.spec().default));
        for (other, value) in overrides.iter() {
            assert_eq!(resolved.values().get(other), Some(value));
        }
    }
}

#[test]
fn rejects_noncanonical_revisions_and_nonboolean_or_duplicate_switches() {
    for wire in ["0", "1", "9223372036854775807"] {
        let encoded = format!("\"{wire}\"");
        let revision: Revision = serde_json::from_str(&encoded).unwrap();
        assert_eq!(serde_json::to_string(&revision).unwrap(), encoded);
    }
    for wire in [
        "0",
        "\"-1\"",
        "\"01\"",
        "\"+1\"",
        "\"9223372036854775808\"",
        "null",
    ] {
        assert!(serde_json::from_str::<Revision>(wire).is_err(), "{wire}");
    }
    let key = RuntimeSwitchKey::SilentSignIn.spec().name;
    for wire in [
        format!(r#"{{"{key}":true,"{key}":false}}"#),
        format!(r#"{{"{key}":"true"}}"#),
        format!(r#"{{"{key}":1}}"#),
        format!(r#"{{"{key}":null}}"#),
        r#"{"unknown":true}"#.to_owned(),
    ] {
        assert!(
            serde_json::from_str::<SwitchValues>(&wire).is_err(),
            "{wire}"
        );
    }
}

#[test]
fn keeps_environment_and_operation_captures_stable() {
    let t = Instant::now();
    let manager = SnapshotCell::platform(Scope::AgentManager);
    let cold = manager.for_operation(t);
    assert_eq!(cold.freshness(), Freshness::ColdFallback);
    assert!(!cold.allows_new_outbound());
    manager
        .install(snapshot(1, &SwitchValues::default()), t, Duration::ZERO)
        .unwrap();
    let captured = manager.for_operation(t);
    let overrides = [(RuntimeSwitchKey::OutboundMessages, false)]
        .into_iter()
        .collect();
    manager
        .install(snapshot(2, &overrides), t, Duration::ZERO)
        .unwrap();
    assert!(captured.allows_new_outbound());
    assert!(!manager.for_operation(t).allows_new_outbound());

    let environment = SnapshotCell::environment(
        Scope::EventGateway,
        RegistryV1::defaults(Scope::EventGateway),
    )
    .unwrap();
    environment.mark_stale();
    let later = environment.for_operation(t + Duration::from_secs(600));
    assert_eq!(later.freshness(), Freshness::Environment);
    assert!(later.allows_new_outbound());
    assert!(SnapshotCell::environment(Scope::EventGateway, SwitchValues::default()).is_err());
}

#[test]
fn projection_preserves_authority_age_and_validates_scope_registry_and_digest() {
    let t = Instant::now();
    let authority_scope = Scope::AgentManager;
    let manager = SnapshotCell::platform(authority_scope);
    let consumer = SnapshotCell::platform(Scope::EventGateway);
    let environment =
        SnapshotCell::environment(authority_scope, RegistryV1::defaults(authority_scope)).unwrap();
    let project = |cell: &SnapshotCell, now| cell.event_gateway_projection(now);
    assert!(project(&manager, t).is_none());
    assert!(project(&environment, t).is_none());
    manager
        .install(
            snapshot(1, &SwitchValues::default()),
            t,
            Duration::from_secs(25),
        )
        .unwrap();
    let project_at = |now| project(&manager, now).unwrap();
    for (elapsed, age_ms, stale) in [
        (Duration::new(4, 999_999_999), 30_000, false),
        (Duration::from_secs(5), 30_000, false),
        (Duration::new(5, 1), 30_001, true),
    ] {
        let projected = project_at(t + elapsed);
        assert_eq!(projected.source_age_ms, age_ms);
        assert_eq!(projected.stale, stale);
    }
    manager.mark_stale();
    let projection = project_at(t + Duration::from_secs(2));
    assert!(projection.stale);
    assert_eq!(projection.values.iter().count(), 2);
    assert_eq!(projection.source_age_ms, 27_000);
    let mut invalid = projection.clone();
    invalid
        .values
        .remove(RuntimeSwitchKey::GatewayContextDiagnostics);
    assert_eq!(
        consumer.install_projection(invalid, t, Duration::ZERO),
        Err(ContractError::InvalidScope)
    );
    let mut invalid = projection.clone();
    invalid.digest.clear();
    assert_eq!(
        consumer.install_projection(invalid, t, Duration::ZERO),
        Err(ContractError::DigestMismatch)
    );
    let mut invalid = projection.clone();
    invalid.version.registry_version += 1;
    assert_eq!(
        consumer.install_projection(invalid, t, Duration::ZERO),
        Err(ContractError::Incompatible)
    );
    consumer
        .install_projection(projection, t, Duration::from_secs(2))
        .unwrap();
    assert!(project(&consumer, t).is_none());
    assert!(consumer
        .for_operation(t + Duration::from_secs(1))
        .allows_new_outbound());
    assert!(!consumer
        .for_operation(t + Duration::from_secs(2))
        .allows_new_outbound());

    manager
        .install(snapshot(2, &SwitchValues::default()), t, Duration::MAX)
        .unwrap();
    let saturated = project_at(t);
    assert_eq!(saturated.source_age_ms, u64::MAX);
    assert!(saturated.stale);
}

#[test]
fn rejects_nonmonotonic_snapshots_without_refreshing_authority() {
    let t = Instant::now();
    let cell = SnapshotCell::platform(Scope::AgentManager);
    let empty = SwitchValues::default();
    cell.install(snapshot(2, &empty), t, Duration::ZERO)
        .unwrap();
    let later = t + Duration::from_secs(10);
    assert_eq!(
        cell.install(snapshot(1, &empty), later, Duration::ZERO),
        Err(ContractError::OlderRevision)
    );
    let other = [(RuntimeSwitchKey::SilentSignIn, true)]
        .into_iter()
        .collect();
    assert_eq!(
        cell.install(snapshot(2, &other), later, Duration::ZERO),
        Err(ContractError::RevisionMismatch)
    );
    let mut foreign = version(3);
    foreign.epoch = Uuid::from_u128(2);
    assert_eq!(
        cell.install(
            ValidatedSnapshot::from_overrides(foreign, &empty).unwrap(),
            later,
            Duration::ZERO
        ),
        Err(ContractError::EpochMismatch)
    );
    assert_eq!(
        cell.install(snapshot(2, &empty), later, Duration::from_secs(10)),
        Ok(InstallResult::Unchanged)
    );
    assert_eq!(
        cell.for_operation(later).source_age(),
        Some(Duration::from_secs(10))
    );
    assert_eq!(
        cell.install(snapshot(2, &empty), later, Duration::from_secs(1)),
        Ok(InstallResult::Refreshed)
    );
    assert_eq!(
        cell.for_operation(later).source_age(),
        Some(Duration::from_secs(1))
    );
}

#[test]
fn stale_projection_keeps_age_and_never_changes_a_captured_policy() {
    let start = Instant::now();
    let manager = SnapshotCell::platform(Scope::AgentManager);
    let gateway = SnapshotCell::platform(Scope::EventGateway);
    let empty = SwitchValues::default();
    let round_trip = Duration::from_millis(100);
    manager
        .install(snapshot(1, &empty), start, Duration::ZERO)
        .unwrap();
    gateway
        .install_projection(
            manager.event_gateway_projection(start).unwrap(),
            start + round_trip,
            round_trip,
        )
        .unwrap();
    let captured = gateway.for_operation(start + round_trip);
    let sent = start + Duration::from_secs(2);
    let received = sent + round_trip;
    let old_success = manager.event_gateway_projection(sent).unwrap();

    manager.mark_stale();
    let failed = manager.event_gateway_projection(sent).unwrap();
    assert_eq!(
        gateway.install_projection(failed.clone(), received, round_trip),
        Ok(InstallResult::MarkedStale)
    );
    assert_eq!(
        gateway.install_projection(failed, received, round_trip + Duration::from_secs(1)),
        Ok(InstallResult::Unchanged)
    );
    assert_eq!(
        gateway.install_projection(old_success, received, round_trip),
        Ok(InstallResult::Unchanged)
    );
    assert_eq!(
        gateway.for_operation(received).source_age(),
        Some(Duration::from_millis(2100))
    );
    assert_eq!(
        gateway.for_operation(received).freshness(),
        Freshness::Stale
    );
    assert_eq!(captured.freshness(), Freshness::Fresh);
    assert_eq!(captured.values(), gateway.for_operation(received).values());

    manager
        .install(snapshot(1, &empty), received, Duration::ZERO)
        .unwrap();
    assert_eq!(
        gateway.install_projection(
            manager.event_gateway_projection(received).unwrap(),
            received + round_trip,
            round_trip
        ),
        Ok(InstallResult::Refreshed)
    );
    assert_eq!(
        gateway.for_operation(received + round_trip).freshness(),
        Freshness::Fresh
    );
}

#[test]
fn a_late_read_failure_cannot_mark_a_newer_authority_observation_stale() {
    let now = Instant::now();
    let cell = SnapshotCell::platform(Scope::AgentManager);
    let observed = now + Duration::from_secs(1);
    cell.install(
        snapshot(1, &SwitchValues::default()),
        observed,
        Duration::ZERO,
    )
    .unwrap();
    cell.mark_stale_since(now);
    assert_eq!(cell.for_operation(observed).freshness(), Freshness::Fresh);
    cell.mark_stale_since(observed);
    assert_eq!(cell.for_operation(observed).freshness(), Freshness::Stale);
}
