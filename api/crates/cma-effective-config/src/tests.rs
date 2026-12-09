use super::*;
use serde_json::{json, Value};
use std::{env::VarError, ffi::OsString, time::Duration};
use time::OffsetDateTime;
use uuid::Uuid;

settings! { EXAMPLES {
    ENABLED: bool = Setting::boolean("EXAMPLE_ENABLED", Scope::Serve, ReadPhase::Startup);
    TIMEOUT: Duration = Setting::duration("EXAMPLE_TIMEOUT", Scope::Serve, ReadPhase::Startup);
} }

fn metadata() -> StartupMetadata {
    StartupMetadata::at(&"a".repeat(40), Uuid::nil(), OffsetDateTime::UNIX_EPOCH).unwrap()
}

fn wire(recorder: Recorder) -> Value {
    serde_json::from_slice(recorder.freeze(metadata()).unwrap().bytes()).unwrap()
}

fn example(service: Service, enabled: bool, origin: Origin) -> Value {
    let mut recorder = Recorder::new(Registry::new(service, EXAMPLES), Mode::Execution);
    recorder.resolve(&TIMEOUT, Duration::from_secs(30), Origin::Default);
    recorder.resolve(&ENABLED, enabled, origin);
    wire(recorder)
}

#[test]
fn matches_canonical_golden_vectors_for_values_and_service() {
    let cases = [
        (
            Service::AgentManager,
            true,
            "39eb3513375fc3962c074601e93b9b748886c1a57466ac204d34d8aa1674ecbf",
        ),
        (
            Service::AgentManager,
            false,
            "5dc1e06f1927de4c6ab6889793bd9ee283774d0650bb746acbb8d65eff8efde8",
        ),
        (
            Service::EventGateway,
            true,
            "8ad47ff3c6dc78653ed0997f45496d829a50c9654409f305d0a8abed74eff275",
        ),
    ];
    for (service, value, expected) in cases {
        assert_eq!(
            example(service, value, Origin::Default)["effective_hash"],
            format!("sha256:{expected}")
        );
    }
    let empty = Recorder::new(Registry::new(Service::AgentManager, &[]), Mode::Execution);
    assert_eq!(
        wire(empty)["effective_hash"],
        "sha256:26156feb49bb902d3e5bf1ad65fd403ab18e51e351a69a0054e048dad051b7d0"
    );
}

#[test]
fn value_hash_ignores_source_and_the_inventory_fingerprint_includes_it() {
    let default = example(Service::AgentManager, true, Origin::Default);
    let explicit = example(Service::AgentManager, true, Origin::Env);
    assert_eq!(default["effective_hash"], explicit["effective_hash"]);
    assert_eq!(default["registry_hash"], explicit["registry_hash"]);
    assert_ne!(default["fingerprint"], explicit["fingerprint"]);
    let reversed = Registry::new(
        Service::AgentManager,
        const { &[TIMEOUT.descriptor(), ENABLED.descriptor()] },
    );
    let mut collector = Recorder::new(reversed, Mode::Execution);
    collector.resolve(&ENABLED, true, Origin::Default);
    collector.resolve(&TIMEOUT, Duration::from_secs(30), Origin::Default);
    assert_eq!(wire(collector), default);
}

#[test]
fn captures_the_winning_bundle_and_the_effective_false() {
    let value = example(
        Service::AgentManager,
        false,
        Origin::StandaloneOverride(BundleId::FeatureSwitches),
    );
    let row = &value["settings"][0];
    assert_eq!(row["value"], false);
    assert_eq!(row["source"], "standalone_override");
    assert_eq!(row["bundle"], "CHRONO_FEATURE_SWITCHES");
    let value = example(
        Service::AgentManager,
        false,
        Origin::FeatureBundle(BundleId::RepositoryRuntimeImages),
    );
    assert_eq!(value["settings"][0]["source"], "feature_bundle");
    assert_eq!(value["settings"][0]["via"], "repository_runtime_images");
}

settings! { PRIVATE_AND_URLS {
    API: HttpOrigin = Setting::http_origin("API", Scope::Serve, ReadPhase::Startup);
    ENDPOINTS: HttpOriginList = Setting::http_origins("ENDPOINTS", Scope::Serve, ReadPhase::Startup);
    INNOCENT: Protected = Setting::protected("LABEL", Scope::Serve, ReadPhase::Startup);
    CREDENTIAL_FLAG: bool = Setting::boolean("EXAMPLE_CrEdEnTiAl_ENABLED", Scope::Serve, ReadPhase::Startup);
    FILE: HttpOrigin = Setting::http_origin("CERT_FILE", Scope::Serve, ReadPhase::Startup);
    SLOT: SecretSlot = Setting::secret_slot("producer.funding.credential", Scope::Serve, ReadPhase::Startup)
        .deferred(Reason::RequestRead);
} }

#[test]
fn suppresses_sensitive_names_and_masks_a_whole_invalid_origin_list() {
    for unsafe_url in [
        "https://example.test/a-canary/..",
        "https://:canary@example.test",
        "https://%61-canary@example.test",
        "https://example.test/?test=canary",
        "https://example.test/#canary",
        "https://@example.test",
        "file:///canary",
        "https://example.test/\\canary",
        "https://example.test/\ncanary",
    ] {
        let mut recorder = Recorder::new(
            Registry::new(Service::AgentManager, PRIVATE_AND_URLS),
            Mode::Execution,
        );
        recorder.resolve_http_origin(&API, "https://example.test:8443/", Origin::Env);
        recorder.resolve_http_origins(
            &ENDPOINTS,
            &["https://safe.example.test", unsafe_url],
            Origin::Env,
        );
        recorder.observe_secret(&INNOCENT, Origin::SecretFile);
        recorder.resolve(&CREDENTIAL_FLAG, true, Origin::Env);
        recorder.resolve_http_origin(&FILE, "https://synthetic-file.example.test", Origin::Env);
        let snapshot = recorder.freeze(metadata()).unwrap();
        let value: Value = serde_json::from_slice(snapshot.bytes()).unwrap();
        assert!(!snapshot.hash_complete());
        assert_eq!(value["coverage"]["unresolved_public"], json!(["ENDPOINTS"]));
        for row in value["settings"].as_array().unwrap() {
            if row["name"] == "API" {
                assert_eq!(row["value"], "https://example.test:8443/");
            } else {
                assert_eq!(row["value"], "[REDACTED]");
            }
        }
        let text = std::str::from_utf8(snapshot.bytes()).unwrap();
        assert!(
            !text.contains("canary")
                && !text.contains("synthetic-file")
                && !text.contains("safe.example")
        );
    }
}

#[test]
fn a_secret_only_lookup_preserves_original_reads_and_never_records_their_values() {
    for synthetic in ["first-rotation", "second-rotation"] {
        let registry = Registry::new(
            Service::AgentManager,
            const { &[INNOCENT.descriptor(), SLOT.descriptor()] },
        );
        let mut recorder = Recorder::new(registry, Mode::Execution);
        let mut reads = Vec::new();
        let mut lookup = RegisteredLookup::new(|name: &str| {
            reads.push(name.to_owned());
            Ok::<_, VarError>(synthetic.to_owned())
        });
        for _ in 0..2 {
            assert_eq!(lookup.read(&INNOCENT, &mut recorder), Ok(synthetic.into()));
            recorder.observe_secret(&INNOCENT, Origin::Env);
        }
        assert_eq!(
            lookup.dynamic_secret(&SLOT, "SYNTHETIC_DYNAMIC_NAME", &mut recorder),
            Ok(synthetic.into())
        );
        recorder.observe_dynamic_secret(&SLOT, Origin::Env);
        assert_eq!(reads, ["LABEL", "LABEL", "SYNTHETIC_DYNAMIC_NAME"]);
        let snapshot = recorder.freeze(metadata()).unwrap();
        let text = std::str::from_utf8(snapshot.bytes()).unwrap();
        assert!(!text.contains(synthetic));
        assert!(!text.contains("SYNTHETIC_DYNAMIC_NAME"));
        assert!(snapshot.hash_complete());
        let state: Value = serde_json::from_slice(snapshot.bytes()).unwrap();
        assert_eq!(
            state["effective_hash"],
            wire(Recorder::new(
                Registry::new(Service::AgentManager, &[]),
                Mode::Execution
            ))["effective_hash"]
        );
    }
}

#[test]
fn a_read_without_a_resolution_and_duplicate_claims_are_incomplete() {
    let mut recorder = Recorder::new(
        Registry::new(Service::AgentManager, EXAMPLES),
        Mode::Execution,
    );
    let mut lookup = RegisteredLookup::new(|_: &str| {
        Err::<String, _>(VarError::NotUnicode(OsString::from("opaque-fixture")))
    });
    assert!(matches!(
        lookup.read(&ENABLED, &mut recorder),
        Err(VarError::NotUnicode(_))
    ));
    recorder.resolve(&TIMEOUT, Duration::ZERO, Origin::Default);
    recorder.resolve(&TIMEOUT, Duration::from_secs(1), Origin::Default);
    let value = wire(recorder);
    assert_eq!(value["hash_complete"], false);
    assert_eq!(
        value["coverage"]["errors"],
        json!([
            {"name":"EXAMPLE_ENABLED","code":"unresolved_read"},
            {"name":"EXAMPLE_TIMEOUT","code":"conflicting_observation"},
        ])
    );
    assert_eq!(value["settings"][0]["source"], Value::Null);
    assert_eq!(value["settings"][1]["value"], "0");
}

settings! { MODES {
    BUILD: bool = Setting::boolean("BUILD", Scope::Build, ReadPhase::Build);
    EFFECT: bool = Setting::boolean("derived.example", Scope::Serve, ReadPhase::Startup)
        .as_effect().with_dependencies(&["PARENT"]);
    FLOAT: f64 = Setting::float64("RATIO", Scope::Serve, ReadPhase::Startup);
    FLOAT32: f32 = Setting::float32("FRACTION", Scope::Serve, ReadPhase::Startup);
    LABEL: Labels = Setting::labels("KIND", Scope::Serve, ReadPhase::Startup, &["ready", "paused"]);
    OPTIONAL: Option<u64> = Setting::optional_unsigned("LIMIT", Scope::Serve, ReadPhase::Startup);
    PARENT: bool = Setting::boolean("PARENT", Scope::Serve, ReadPhase::Conditional);
    BUNDLE: Bundle = Setting::bundle("CHRONO_FEATURE_SWITCHES", Scope::Serve, ReadPhase::Startup);
} }

#[test]
fn represents_effects_and_does_not_invent_values_for_inactive_settings() {
    let mut recorder = Recorder::new(Registry::new(Service::EventGateway, MODES), Mode::Execution);
    recorder.mark(&PARENT, State::IgnoredCompat(Reason::CompatibilityInput));
    recorder.resolve(&EFFECT, false, Origin::Derived);
    recorder.resolve(&FLOAT, -0.0, Origin::Default);
    recorder.resolve(&FLOAT32, 1.0, Origin::Env);
    recorder.resolve_label(&LABEL, 1, Origin::Env);
    recorder.resolve(&OPTIONAL, None, Origin::Default);
    recorder.observe_bundle(&BUNDLE, Origin::Env);
    let value = wire(recorder);
    assert_eq!(value["hash_complete"], true);
    assert_eq!(value["effects"][0]["depends_on"], json!(["PARENT"]));
    assert_eq!(value["effects"][0]["via"], "derived");
    let rows = value["settings"].as_array().unwrap();
    let row = |name| rows.iter().find(|row| row["name"] == name).unwrap();
    assert_eq!(row("BUILD")["state"], "not_applicable");
    assert_eq!(row("PARENT")["source"], Value::Null);
    assert_eq!(row("PARENT")["state"], "ignored_compat");
    assert_eq!(row("LIMIT")["value"], Value::Null);
    assert_eq!(row("LIMIT")["state"], "effective");
    assert_eq!(row("RATIO")["value"], "8000000000000000");
    assert_eq!(row("FRACTION")["value"], "3f800000");
    assert_eq!(row("KIND")["value"], "paused");
    assert_eq!(row("CHRONO_FEATURE_SWITCHES")["value"], "[EXPANDED]");
}

#[test]
fn a_float_or_enum_that_cannot_be_projected_is_incomplete() {
    let registry = Registry::new(
        Service::AgentManager,
        const { &[FLOAT.descriptor(), LABEL.descriptor()] },
    );
    let mut recorder = Recorder::new(registry, Mode::Execution);
    recorder.resolve(&FLOAT, f64::NAN, Origin::Env);
    recorder.resolve_label(&LABEL, usize::MAX, Origin::Env);
    let value = wire(recorder);
    assert_eq!(value["hash_complete"], false);
    assert_eq!(
        value["coverage"]["unresolved_public"],
        json!(["KIND", "RATIO"])
    );
}

#[test]
fn duplicates_and_unknown_dependencies_are_invalid_registries() {
    let duplicate = Registry::new(
        Service::AgentManager,
        const { &[ENABLED.descriptor(), ENABLED.descriptor()] },
    );
    let missing = Registry::new(Service::AgentManager, const { &[EFFECT.descriptor()] });
    for registry in [duplicate, missing] {
        assert_eq!(
            registry.max_snapshot_bytes(),
            Err(EncodeError::InvalidRegistry)
        );
    }
}

#[test]
fn the_first_snapshot_owns_emission_and_http_bytes_match_the_event_payload() {
    let cell = StartupSnapshotCell::new();
    assert!(cell.startup_snapshot().is_none());
    let registry = Registry::new(Service::AgentManager, &[]);
    let snapshot = cell
        .install(
            Recorder::new(registry, Mode::Execution)
                .freeze(metadata())
                .unwrap(),
        )
        .unwrap();
    assert!(cell
        .install(
            Recorder::new(registry, Mode::Execution)
                .freeze(metadata())
                .unwrap()
        )
        .is_none());
    let line = snapshot.event_line();
    let body = cell.startup_snapshot().unwrap();
    assert!(line
        .windows(body.bytes().len())
        .any(|bytes| bytes == body.bytes()));
    assert!(line.ends_with(b"}\n"));
    assert!(line.len() <= registry.max_snapshot_bytes().unwrap());
    let event: Value = serde_json::from_slice(&line).unwrap();
    assert_eq!(event["event"], "effective_config");
    assert_eq!(event["level"], "INFO");
    assert_eq!(event["target"], "cma_effective_config");
    assert_eq!(event["payload"]["schema_version"], 1);
}
