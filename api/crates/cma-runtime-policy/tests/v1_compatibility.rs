//! Frozen V1 samples from the original runtime settings contract. Future registries
//! can change their defaults without changing the meaning of these samples.

use std::time::{Duration, Instant};

use cma_runtime_policy::{
    ContractError, InstallResult, Projection, RegistryV1, Revision, RuntimePolicyReader,
    RuntimeSwitchKey, Scope, SnapshotCell, SnapshotVersion, SwitchValues, ValidatedSnapshot,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use uuid::Uuid;

const PROJECTION: &str = include_str!("fixtures/v1/gateway-projection.json");
const POLICY: &str = include_str!("fixtures/v1/policy-row.json");
const RECEIPT: &str = include_str!("fixtures/v1/receipt-row.json");

#[derive(Deserialize)]
struct StoredRevision {
    #[serde(rename = "$numberLong")]
    value: Revision,
}

#[derive(Deserialize)]
struct StoredVersion {
    epoch: Uuid,
    revision: StoredRevision,
    document_schema_version: u16,
    registry_version: u16,
    defaults_hash: String,
}

impl From<StoredVersion> for SnapshotVersion {
    fn from(stored: StoredVersion) -> Self {
        Self {
            epoch: stored.epoch,
            revision: stored.revision.value,
            document_schema_version: stored.document_schema_version,
            registry_version: stored.registry_version,
            defaults_hash: stored.defaults_hash,
        }
    }
}

#[derive(Deserialize)]
struct StoredPolicyFixture {
    #[serde(flatten)]
    version: StoredVersion,
    overrides: SwitchValues,
}

#[derive(Deserialize)]
struct StoredReceiptFixture {
    #[serde(flatten)]
    version: StoredVersion,
    diff: Vec<RecordedDiff>,
}

#[derive(Deserialize)]
struct RecordedDiff {
    key: RuntimeSwitchKey,
    before_override: Option<bool>,
    after_override: Option<bool>,
    before_effective: bool,
    after_effective: bool,
}

#[test]
fn v1_defaults_hash_and_migration_checksum_are_frozen() {
    let projection: Projection = serde_json::from_str(PROJECTION).unwrap();
    assert_eq!(RegistryV1::VERSION, 1);
    assert_eq!(
        RegistryV1::defaults_hash(),
        projection.version.defaults_hash
    );
    assert_eq!(RegistryV1::keys(Scope::AgentManager).count(), 13);

    // The original migration binds the schema bytes and the V1 defaults hash.
    // This fixture pins those inputs without invoking the store or a migrator.
    let mut hash = Sha256::new();
    hash.update("am-platform-runtime-switches-v1");
    hash.update(include_bytes!(
        "../../cma/src/store/runtime_switches/schema.rs"
    ));
    hash.update(RegistryV1::defaults_hash());
    assert_eq!(
        format!("{:x}", hash.finalize()),
        "3dfa1a617508388da141576d6c680278235de6877fd94b53d116a72f79f6afd9"
    );
}

#[test]
fn v1_stored_policy_round_trips_through_the_gateway_projection() {
    let stored: StoredPolicyFixture = serde_json::from_str(POLICY).unwrap();
    let version = SnapshotVersion::from(stored.version);
    assert_eq!(
        version,
        SnapshotVersion::v1(version.epoch, version.revision)
    );
    assert_eq!(version.revision.get(), 9_007_199_254_740_993);

    let snapshot = ValidatedSnapshot::from_overrides(version, &stored.overrides).unwrap();
    assert_eq!(
        snapshot
            .values()
            .get(RuntimeSwitchKey::SandboxDetailTimings),
        Some(true)
    );
    assert_eq!(
        snapshot.values().get(RuntimeSwitchKey::OutboundMessages),
        Some(false)
    );

    let now = Instant::now();
    let manager = SnapshotCell::platform(Scope::AgentManager);
    manager
        .install(snapshot, now, Duration::from_millis(7))
        .unwrap();
    let gateway_projection = manager.event_gateway_projection(now).unwrap();
    assert_eq!(
        serde_json::to_value(gateway_projection).unwrap(),
        serde_json::from_str::<Value>(PROJECTION).unwrap()
    );

    let gateway = SnapshotCell::platform(Scope::EventGateway);
    let projection: Projection = serde_json::from_str(PROJECTION).unwrap();
    assert_eq!(
        gateway.install_projection(projection, now, Duration::ZERO),
        Ok(InstallResult::Installed)
    );
    let policy = gateway.for_operation(now);
    assert_eq!(
        policy.enabled(RuntimeSwitchKey::OutboundMessages),
        Some(false)
    );
    assert!(!policy.allows_new_outbound());
    assert_eq!(policy.enabled(RuntimeSwitchKey::SandboxDetailTimings), None);
}

#[test]
fn v1_receipt_distinguishes_explicit_false_from_restored_default() {
    let stored: StoredPolicyFixture = serde_json::from_str(POLICY).unwrap();
    let receipt: StoredReceiptFixture = serde_json::from_str(RECEIPT).unwrap();
    let version = SnapshotVersion::from(receipt.version);
    assert_eq!(version, stored.version.into());
    let after = ValidatedSnapshot::from_overrides(version.clone(), &stored.overrides).unwrap();

    let [reset, disable] = receipt.diff.as_slice() else {
        panic!("expected a reset and an explicit disable in the fixture");
    };
    assert_eq!(reset.key, RuntimeSwitchKey::SandboxDetailTimings);
    assert_eq!(
        (reset.before_override, reset.after_override),
        (Some(false), None)
    );
    assert_eq!(disable.key, RuntimeSwitchKey::OutboundMessages);
    assert_eq!(
        (disable.before_override, disable.after_override),
        (None, Some(false))
    );

    let mut before_overrides = stored.overrides;
    before_overrides.insert(reset.key, false);
    before_overrides.remove(disable.key);
    let before = ValidatedSnapshot::from_overrides(version, &before_overrides).unwrap();
    for diff in [reset, disable] {
        assert_eq!(before.values().get(diff.key), Some(diff.before_effective));
        assert_eq!(after.values().get(diff.key), Some(diff.after_effective));
    }
}

#[test]
fn v1_projection_rejects_incompatible_versions_and_key_sets() {
    let gateway = SnapshotCell::platform(Scope::EventGateway);
    let now = Instant::now();
    let fixture: Projection = serde_json::from_str(PROJECTION).unwrap();

    let mut unknown_schema = fixture.clone();
    unknown_schema.version.document_schema_version += 1;
    let mut unknown_registry = fixture.clone();
    unknown_registry.version.registry_version += 1;
    let mut changed_defaults = fixture.clone();
    changed_defaults.version.defaults_hash.clear();
    let mut missing_key = fixture.clone();
    missing_key
        .values
        .remove(RuntimeSwitchKey::GatewayContextRetry);
    let mut extra_key = fixture;
    extra_key
        .values
        .insert(RuntimeSwitchKey::SilentSignIn, false);

    for (projection, expected) in [
        (unknown_schema, ContractError::Incompatible),
        (unknown_registry, ContractError::Incompatible),
        (changed_defaults, ContractError::Incompatible),
        (missing_key, ContractError::InvalidScope),
        (extra_key, ContractError::InvalidScope),
    ] {
        assert_eq!(
            gateway.install_projection(projection, now, Duration::ZERO),
            Err(expected)
        );
        assert!(gateway.for_operation(now).version().is_none());
    }

    let mut wire: Value = serde_json::from_str(PROJECTION).unwrap();
    wire["values"]["future_switch"] = json!(false);
    assert!(serde_json::from_value::<Projection>(wire).is_err());
}
