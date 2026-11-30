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
    assert_eq!(defaults.iter().count(), 13);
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
    assert_eq!(RegistryV1::keys(Scope::EventGateway).count(), 3);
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
    let manager = SnapshotCell::platform(Scope::AgentManager);
    let gateway = SnapshotCell::platform(Scope::EventGateway);
    manager
        .install(
            snapshot(1, &SwitchValues::default()),
            t,
            Duration::from_secs(25),
        )
        .unwrap();
    manager.mark_stale();
    let projection = manager
        .event_gateway_projection(t + Duration::from_secs(2))
        .unwrap();
    assert!(projection.stale);
    assert_eq!(projection.values.iter().count(), 3);
    assert_eq!(projection.source_age_ms, 27_000);
    let mut invalid = projection.clone();
    invalid.values.remove(RuntimeSwitchKey::GatewayContextRetry);
    assert_eq!(
        gateway.install_projection(invalid, t, Duration::ZERO),
        Err(ContractError::InvalidScope)
    );
    let mut invalid = projection.clone();
    invalid.digest.clear();
    assert_eq!(
        gateway.install_projection(invalid, t, Duration::ZERO),
        Err(ContractError::DigestMismatch)
    );
    let mut invalid = projection.clone();
    invalid.version.registry_version += 1;
    assert_eq!(
        gateway.install_projection(invalid, t, Duration::ZERO),
        Err(ContractError::Incompatible)
    );
    gateway
        .install_projection(projection, t, Duration::from_secs(2))
        .unwrap();
    assert!(gateway
        .for_operation(t + Duration::from_secs(1))
        .allows_new_outbound());
    assert!(!gateway
        .for_operation(t + Duration::from_secs(2))
        .allows_new_outbound());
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
