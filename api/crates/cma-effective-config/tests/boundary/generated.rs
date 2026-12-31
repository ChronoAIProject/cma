use cma_effective_config::{
    settings, Bundle, BundleId, EncodeError, HttpOrigin, HttpOriginList, Labels, Mode, Origin,
    Protected, ReadPhase, Reason, Recorder, Registry, Scope, SecretSlot, Service, Setting,
    StartupMetadata, State,
};
use serde::Serialize;
use serde_json::{json, Value};
use std::time::Duration;
use time::OffsetDateTime;
use uuid::Uuid;

#[path = "../../src/wire_variants/serde_probe_tests.rs"]
mod serde_probe;
use serde_probe::UnitVariant;

macro_rules! constructor_fixture {
    ($scope:expr, $phase:expr) => {
        settings! { DESCRIPTORS {
            SIGNED: i64 = Setting::integer("MiXeD.A", $scope, $phase);
            BOOLEAN: bool = Setting::boolean("B", $scope, $phase);
            CONTAINER: Bundle = Setting::bundle("C", $scope, $phase);
            DURATION: Duration = Setting::duration("D", $scope, $phase);
            OPTION_BOOL: Option<bool> = Setting::optional_boolean("E", $scope, $phase);
            FLOAT32: f32 = Setting::float32("F", $scope, $phase);
            FLOAT64: f64 = Setting::float64("G", $scope, $phase);
            ORIGIN: HttpOrigin = Setting::http_origin("H", $scope, $phase);
            OPTION_SIGNED: Option<i64> = Setting::optional_integer("I", $scope, $phase);
            ORIGIN_LIST: HttpOriginList = Setting::http_origins("J", $scope, $phase);
            LABEL: Labels = Setting::labels("L", $scope, $phase, &["D.O-T_9", "Second"]);
            OPTION_DURATION: Option<Duration> =
                Setting::optional_duration("N", $scope, $phase);
            PROTECTED: Protected = Setting::protected("P", $scope, $phase);
            SLOT: SecretSlot = Setting::secret_slot("S", $scope, $phase);
            UNSIGNED: u64 = Setting::unsigned("U", $scope, $phase);
            OPTION_UNSIGNED: Option<u64> =
                Setting::optional_unsigned("V", $scope, $phase);
        } }
    };
}

constructor_fixture!(Scope::Serve, ReadPhase::Startup);

mod alternate {
    use super::*;

    constructor_fixture!(Scope::Execution, ReadPhase::Conditional);
}

#[test]
fn typed_setting_macros_keep_every_constructor() {
    const EXACT_NAME: &str = SIGNED.descriptor().name();
    assert_eq!(EXACT_NAME, "MiXeD.A");
    assert_eq!(
        DESCRIPTORS
            .iter()
            .map(|descriptor| descriptor.name())
            .collect::<Vec<_>>(),
        ["MiXeD.A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "L", "N", "P", "S", "U", "V"]
    );
    let registry = Registry::new(Service::WebBuild, DESCRIPTORS);
    let mut recorder = Recorder::new(registry, Mode::Execution);
    recorder.resolve(&SIGNED, -31, Origin::Env);
    recorder.resolve(&BOOLEAN, false, Origin::Env);
    recorder.observe_bundle(&CONTAINER, Origin::Env);
    recorder.resolve(&DURATION, Duration::from_nanos(4_000_000_031), Origin::Env);
    recorder.resolve(&OPTION_BOOL, Some(false), Origin::Env);
    recorder.resolve(&FLOAT32, 1.5, Origin::Env);
    recorder.resolve(&FLOAT64, -1.5, Origin::Env);
    recorder.resolve_http_origin(&ORIGIN, "HTTP://Example.test:80/", Origin::Env);
    recorder.resolve(&OPTION_SIGNED, Some(-17), Origin::Env);
    recorder.resolve_http_origins(&ORIGIN_LIST, &["https://two.example.test"], Origin::Env);
    recorder.resolve_label(&LABEL, 0, Origin::Env);
    recorder.resolve(
        &OPTION_DURATION,
        Some(Duration::from_nanos(31)),
        Origin::Env,
    );
    recorder.observe_secret(&PROTECTED, Origin::Env);
    recorder.observe_dynamic_secret(&SLOT, Origin::Env);
    recorder.resolve(&UNSIGNED, u64::MAX, Origin::Env);
    recorder.resolve(&OPTION_UNSIGNED, None, Origin::Env);

    let metadata = StartupMetadata::at("", Uuid::nil(), OffsetDateTime::UNIX_EPOCH).unwrap();
    let snapshot = recorder.freeze(metadata).unwrap();
    assert!(snapshot.hash_complete());
    let wire: Value = serde_json::from_slice(snapshot.bytes()).unwrap();
    assert_eq!(
        wire["registry_hash"],
        "sha256:cea13e232fc7249a62e381e95ee6ed0678e6b3cfc6fb585752a768a9c7fc97de"
    );
    let rows = wire["settings"].as_array().unwrap();
    let expected = [
        ("B", "bool", json!(false), false),
        ("C", "bundle", json!("[EXPANDED]"), false),
        ("D", "duration_ns", json!("4000000031"), false),
        ("E", "optional_bool", json!(false), false),
        ("F", "f32", json!("3fc00000"), false),
        ("G", "f64", json!("bff8000000000000"), false),
        ("H", "http_origin", json!("HTTP://Example.test:80/"), false),
        ("I", "optional_integer", json!("-17"), false),
        (
            "J",
            "http_origin_list",
            json!(["https://two.example.test"]),
            false,
        ),
        ("L", "enum", json!("D.O-T_9"), false),
        ("MiXeD.A", "integer", json!("-31"), false),
        ("N", "optional_duration_ns", json!("31"), false),
        ("P", "secret", json!("[REDACTED]"), true),
        ("S", "secret", json!("[REDACTED]"), true),
        ("U", "integer", json!("18446744073709551615"), false),
        ("V", "optional_integer", Value::Null, false),
    ];
    assert_eq!(rows.len(), expected.len());
    for (row, (name, kind, value, redacted)) in rows.iter().zip(expected) {
        assert_eq!(
            row,
            &json!({
                "name": name, "kind": kind, "state": "effective",
                "value": value, "source": "env", "redacted": redacted
            })
        );
    }
    assert_eq!(wire["effects"], json!([]));
    assert_eq!(
        wire["coverage"],
        json!({"unresolved_public": [], "errors": []})
    );
}

#[test]
fn typed_setting_constructors_keep_the_supplied_scope_and_phase() {
    let registry = Registry::new(Service::WebBuild, alternate::DESCRIPTORS);
    assert_eq!(registry.max_snapshot_bytes(), Ok(7_398));

    let metadata = StartupMetadata::at("", Uuid::nil(), OffsetDateTime::UNIX_EPOCH).unwrap();
    let snapshot = Recorder::new(registry, Mode::BackendFree)
        .freeze(metadata)
        .unwrap();
    let wire: Value = serde_json::from_slice(snapshot.bytes()).unwrap();
    assert_eq!(
        wire["registry_hash"],
        "sha256:5f842999339ef8506cb14a3838bbe1543a1afeb406e59d2c9762baad61ade0a0"
    );
    assert_eq!(wire["settings"][0]["state"], "not_applicable");
    assert_eq!(wire["settings"][0]["reason"], "outside_scope");
    assert!(snapshot.hash_complete());
}

fn clone_value<T: Clone>(value: &T) -> T {
    T::clone(value)
}

fn assert_distinct_clones<T: Copy + Eq>(cases: &[T]) {
    for (index, value) in cases.iter().enumerate() {
        let cloned = clone_value(value);
        assert_eq!(
            std::mem::discriminant(&cloned),
            std::mem::discriminant(value)
        );
        assert!(cloned == *value, "clone of variant {index}");
        for (other_index, other) in cases.iter().enumerate() {
            assert_eq!(
                value == other,
                index == other_index,
                "{index} and {other_index}"
            );
        }
    }
}

fn assert_wire_tags<T: Copy + Eq + Serialize>(enum_name: &str, cases: &[(T, &str)]) {
    let values: Vec<_> = cases.iter().map(|(value, _)| *value).collect();
    assert_distinct_clones(&values);
    for (index, (value, tag)) in cases.iter().enumerate() {
        assert_eq!(serde_json::to_value(value).unwrap(), json!(tag));
        assert_eq!(
            value.serialize(UnitVariant::Capture).unwrap(),
            (enum_name, index as u32, *tag),
        );
        assert_eq!(
            value
                .serialize(UnitVariant::Refuse)
                .unwrap_err()
                .to_string(),
            "synthetic variant refusal",
        );
    }
}

#[test]
fn public_enums_keep_generated_tags_and_payload_equality() {
    assert_wire_tags(
        "Mode",
        &[
            (Mode::Execution, "execution"),
            (Mode::BackendFree, "backend-free"),
            (Mode::OperatorCommand, "operator-command"),
            (Mode::Build, "build"),
        ],
    );
    assert_wire_tags(
        "Scope",
        &[
            (Scope::Serve, "serve"),
            (Scope::Execution, "execution"),
            (Scope::BackendFree, "backend_free"),
            (Scope::OperatorCommand, "operator_command"),
            (Scope::Build, "build"),
        ],
    );
    assert_wire_tags(
        "ReadPhase",
        &[
            (ReadPhase::Startup, "startup"),
            (ReadPhase::Conditional, "conditional"),
            (ReadPhase::Deferred, "deferred"),
            (ReadPhase::OperatorCommand, "operator_command"),
            (ReadPhase::Build, "build"),
        ],
    );
    assert_distinct_clones(&[Service::WebBuild]);
    assert_eq!(
        serde_json::to_value(Service::WebBuild).unwrap(),
        "web-build"
    );
    assert_eq!(
        Service::WebBuild.serialize(UnitVariant::Capture).unwrap(),
        ("Service", 2, "web-build"),
    );
    assert_wire_tags(
        "BundleId",
        &[
            (BundleId::FeatureSwitches, "feature_switches"),
            (
                BundleId::RepositoryRuntimeImages,
                "repository_runtime_images",
            ),
        ],
    );
    assert_wire_tags(
        "Reason",
        &[
            (Reason::OutsideScope, "outside_scope"),
            (Reason::ConditionDisabled, "condition_disabled"),
            (Reason::CompatibilityInput, "compatibility_input"),
            (Reason::StagingOnly, "staging_only"),
            (Reason::BackgroundRead, "background_read"),
            (Reason::RequestRead, "request_read"),
            (Reason::Rotation, "rotation"),
            (Reason::OperatorOnly, "operator_only"),
            (Reason::BuildOnly, "build_only"),
            (Reason::MissingObservation, "missing_observation"),
        ],
    );
    assert_distinct_clones(&[
        Origin::Default,
        Origin::Env,
        Origin::SecretFile,
        Origin::Derived,
        Origin::FeatureBundle(BundleId::FeatureSwitches),
        Origin::FeatureBundle(BundleId::RepositoryRuntimeImages),
        Origin::StandaloneOverride(BundleId::FeatureSwitches),
        Origin::StandaloneOverride(BundleId::RepositoryRuntimeImages),
    ]);
    assert_distinct_clones(&[
        State::Effective,
        State::NotApplicable(Reason::OutsideScope),
        State::NotApplicable(Reason::ConditionDisabled),
        State::IgnoredCompat(Reason::CompatibilityInput),
        State::IgnoredCompat(Reason::StagingOnly),
        State::Deferred(Reason::RequestRead),
        State::Deferred(Reason::BackgroundRead),
    ]);
    let errors = [
        (EncodeError::InvalidRegistry, "InvalidRegistry"),
        (EncodeError::RegistryTooLarge, "RegistryTooLarge"),
        (EncodeError::Metadata, "Metadata"),
        (EncodeError::Encoding, "Encoding"),
        (EncodeError::SnapshotTooLarge, "SnapshotTooLarge"),
    ];
    assert_distinct_clones(&errors.map(|(error, _)| error));
    for (error, debug) in errors {
        assert_eq!(format!("{error:?}"), debug);
    }
}
