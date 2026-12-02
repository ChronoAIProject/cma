use std::{collections::BTreeMap, fs, path::Path, time::Duration};

use cma_runtime_policy::{
    versioned::{
        AcceptanceBinding, AcceptanceDecision, AcceptanceDecisions, AcceptanceKey,
        AcceptanceProfile, AcceptanceProjection, AcceptanceRegistry, DecisionReason,
        DecisionSource, Readiness, RecordedSwitchDecision, ValidationError,
    },
    Environment, Projection, Revision, Scope,
};
use serde_json::{json, Value};
use uuid::Uuid;

const V2: &str = include_str!("fixtures/v2/gateway-projection.json");
const V1: &str = include_str!("fixtures/v1/gateway-projection.json");

fn staging_gateway() -> AcceptanceBinding {
    AcceptanceBinding {
        environment: Environment::Staging,
        profile: AcceptanceProfile::V2,
        scope: Scope::EventGateway,
        epoch: Uuid::from_u128(1),
    }
}

#[test]
fn authority_round_trips_v2_and_preserves_explicit_false() {
    let wire: AcceptanceProjection = serde_json::from_str(V2).unwrap();
    let binding = staging_gateway();
    let revision = Revision::new(9_007_199_254_740_993).unwrap();
    let decisions =
        AcceptanceDecisions::try_from_entries(AcceptanceRegistry::keys(binding.scope).map(|key| {
            let decision = if key == AcceptanceKey::ExternalOutcomeObservation {
                AcceptanceDecision {
                    enabled: Some(false),
                    source: DecisionSource::PlatformOverride,
                    readiness: Readiness::Ready,
                    reason: DecisionReason::Resolved,
                    change_revision: Some(revision),
                }
            } else {
                AcceptanceDecision::startup(false, false)
            };
            (key, decision)
        }))
        .unwrap();
    let issued =
        AcceptanceProjection::from_authority(binding, revision, decisions, 7, false).unwrap();
    assert_eq!(issued, wire);
    let captured = wire.validate(binding).unwrap();
    assert_eq!(captured.binding(), binding);
    assert_eq!(captured.version().revision, revision);
    assert_eq!(captured.source_age(), Duration::from_millis(7));
    assert_eq!(
        captured
            .decisions()
            .get(AcceptanceKey::ExternalOutcomeObservation)
            .unwrap()
            .enabled,
        Some(false)
    );
    assert!(!captured.is_stale());
    let mut stale = issued;
    stale.stale = true;
    stale.source_age_ms = 42;
    let stale = stale.validate(binding).unwrap();
    assert_eq!(stale.digest(), captured.digest());
    assert_eq!(stale.source_age(), Duration::from_millis(42));
    assert!(stale.is_stale());
}

#[test]
fn v1_and_v2_keep_distinct_wire_and_key_contracts() {
    assert!(serde_json::from_str::<Projection>(V1).is_ok());
    assert!(serde_json::from_str::<Projection>(V2).is_err());
    assert!(serde_json::from_str::<AcceptanceProjection>(V1).is_err());
    let wire: Value = serde_json::from_str(V2).unwrap();
    for (field, replacement) in [("profile", json!("other")), ("unexpected", json!(true))] {
        let mut unknown = wire.clone();
        unknown[field] = replacement;
        assert!(serde_json::from_value::<AcceptanceProjection>(unknown).is_err());
    }
    let key = AcceptanceKey::ExternalOutcomeObservation.spec().name;
    let decision = &wire["decisions"][key];
    let duplicate = format!(r#"{{"{key}":{decision},"{key}":{decision}}}"#);
    assert!(serde_json::from_str::<AcceptanceDecisions>(&duplicate).is_err());
    assert!(
        serde_json::from_str::<AcceptanceDecisions>(r#"{"CMAEG_REPLICAS_ENABLED":false}"#).is_err()
    );
}

#[test]
fn rejects_wrong_binding_schema_digest_and_key_scope() {
    let wire: AcceptanceProjection = serde_json::from_str(V2).unwrap();
    let binding = staging_gateway();
    for wrong in [
        AcceptanceBinding {
            environment: Environment::Unknown,
            ..binding
        },
        AcceptanceBinding {
            environment: Environment::Production,
            ..binding
        },
        AcceptanceBinding {
            scope: Scope::AgentManager,
            ..binding
        },
        AcceptanceBinding {
            epoch: Uuid::from_u128(2),
            ..binding
        },
    ] {
        assert_eq!(wire.clone().validate(wrong), Err(ValidationError::Binding));
    }
    let mut unsupported = wire.clone();
    unsupported.version.registry_version = 1;
    assert_eq!(
        unsupported.validate(binding),
        Err(ValidationError::Incompatible)
    );
    let mut defaults = wire.clone();
    defaults.version.defaults_digest =
        AcceptanceRegistry::defaults_digest(Environment::Production).unwrap();
    assert_eq!(defaults.validate(binding), Err(ValidationError::Defaults));

    let mut missing = wire.clone();
    missing.decisions =
        AcceptanceDecisions::try_from_entries(wire.decisions.iter().skip(1)).unwrap();
    assert_eq!(missing.validate(binding), Err(ValidationError::KeySet));

    let mut extra = wire.clone();
    extra.decisions = AcceptanceDecisions::try_from_entries(wire.decisions.iter().chain([(
        AcceptanceKey::IncrementalText,
        AcceptanceDecision::startup(false, false),
    )]))
    .unwrap();
    assert_eq!(extra.validate(binding), Err(ValidationError::KeySet));

    let mut altered = wire;
    altered.digest.clear();
    assert_eq!(altered.validate(binding), Err(ValidationError::Digest));
}

#[test]
fn rejects_inconsistent_decisions_and_preserves_historical_values() {
    let wire: AcceptanceProjection = serde_json::from_str(V2).unwrap();
    let binding = staging_gateway();
    let key = AcceptanceKey::ExternalOutcomeObservation;
    let invalid = AcceptanceDecision {
        enabled: Some(false),
        source: DecisionSource::EnvironmentDefault,
        readiness: Readiness::Ready,
        reason: DecisionReason::Resolved,
        change_revision: Some(wire.version.revision),
    };
    let decisions = AcceptanceDecisions::try_from_entries(
        wire.decisions
            .iter()
            .map(|(k, existing)| (k, if k == key { invalid } else { existing })),
    )
    .unwrap();
    assert_eq!(
        AcceptanceProjection::from_authority(binding, wire.version.revision, decisions, 0, false),
        Err(ValidationError::Decision)
    );

    let past: RecordedSwitchDecision =
        serde_json::from_str(r#"{"override_value":null,"effective":false}"#).unwrap();
    assert!(past.agrees_with_override());
    assert!(!past.effective);
    assert!(!RecordedSwitchDecision {
        override_value: Some(true),
        ..past
    }
    .agrees_with_override());
}

#[test]
fn acceptance_registry_matches_catalog_candidates_and_qualified_defaults() {
    let entries =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../config/switch-registry/entries");
    let mut catalog = BTreeMap::new();
    for shard in fs::read_dir(entries).unwrap() {
        let path = shard.unwrap().path();
        if path.extension().is_none_or(|extension| extension != "json") {
            continue;
        }
        let shard: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        for entry in shard["entries"].as_array().into_iter().flatten() {
            if entry["runtime_eligibility"]["profile"] == AcceptanceRegistry::PROFILE_ID {
                let key = entry["key"].as_str().unwrap().to_owned();
                assert!(catalog.insert(key, entry.clone()).is_none());
            }
        }
    }

    for key in AcceptanceKey::ALL {
        let spec = key.spec();
        let entry = catalog
            .remove(spec.name)
            .expect("acceptance switch catalogued");
        let owner = serde_json::to_value(spec.owner).unwrap();
        assert_eq!(
            entry["id"],
            format!("{}:{}", owner.as_str().unwrap(), spec.name)
        );
        assert_eq!(entry["service"], owner);
        assert_eq!(entry["default"]["literal"], spec.startup_default);
        assert_eq!(
            entry["environment_defaults"],
            json!({
                "staging": spec.qualified_defaults.staging,
                "production": false,
            })
        );
        assert_eq!(
            entry["rollback_class"],
            serde_json::to_value(spec.rollback).unwrap()
        );
    }
    assert!(catalog.is_empty(), "unregistered acceptance candidates");
}
