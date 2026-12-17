use super::*;
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};

const RETAINED_DEFAULTS: &str = "e3e79156e34322e63373d6640440660acaf3983ee4d2af673582d6052c35b5b0";

#[test]
fn retired_context_value_preserves_stored_policy_and_projection_digests() {
    for enabled in [false, true] {
        let mut version = SnapshotVersion::v1(uuid::Uuid::from_u128(1), Revision::ZERO);
        version.defaults_hash = RETAINED_DEFAULTS.into();
        let overrides = [
            (RuntimeSwitchKey::RetiredContextRetry, enabled),
            (RuntimeSwitchKey::GatewayContextDiagnostics, true),
        ]
        .into_iter()
        .collect();
        let stored = ValidatedSnapshot::from_overrides(version.clone(), &overrides).unwrap();
        let manager = SnapshotCell::platform(Scope::AgentManager);
        let now = Instant::now();
        manager.install(stored, now, Duration::ZERO).unwrap();
        let projection = manager.event_gateway_projection(now).unwrap();
        let mut expected = Sha256::new();
        expected.update(b"cma-runtime-switch-projection-v1\n");
        expected.update(b"event_gateway");
        expected.update(RETAINED_DEFAULTS.as_bytes());
        for (name, value) in [
            ("CMAEG_CONTEXT_DIAGNOSTICS_ENABLED", true),
            ("CMAEG_CONTEXT_RETRY_ENABLED", enabled),
            ("CMAEG_OUTBOUND_MESSAGES_WRITES_ENABLED", true),
        ] {
            expected.update(name.as_bytes());
            expected.update([u8::from(value)]);
        }
        assert_eq!(projection.digest, format!("{:x}", expected.finalize()));
        let encoded = serde_json::to_string(&projection).unwrap();
        let gateway = SnapshotCell::platform(Scope::EventGateway);
        gateway
            .install_projection(serde_json::from_str(&encoded).unwrap(), now, Duration::ZERO)
            .unwrap();
        let policy = gateway.for_operation(now);
        assert_eq!(policy.enabled(RuntimeSwitchKey::RetiredContextRetry), None);
        assert_eq!(
            policy.enabled(RuntimeSwitchKey::GatewayContextDiagnostics),
            Some(true)
        );
        assert!(policy.allows_new_outbound());
        let mut tampered = projection;
        tampered
            .values
            .insert(RuntimeSwitchKey::RetiredContextRetry, !enabled);
        assert_eq!(
            gateway.install_projection(tampered, now, Duration::ZERO),
            Err(ContractError::DigestMismatch)
        );
    }
}

#[test]
fn current_registry_never_defaults_or_admits_the_retired_value() {
    let retired = RuntimeSwitchKey::RetiredContextRetry;
    for scope in [Scope::AgentManager, Scope::EventGateway] {
        assert!(!RegistryV1::keys(scope).any(|key| key == retired));
        let mut values = RegistryV1::defaults(scope);
        assert_eq!(values.get(retired), None);
        values.insert(retired, true);
        assert_eq!(
            ValidatedSnapshot::from_effective(
                SnapshotVersion::v1(uuid::Uuid::from_u128(1), Revision::ZERO),
                scope,
                values,
            ),
            Err(ContractError::InvalidScope)
        );
    }
}
