use cma_effective_config::{
    Bundle, BundleId, EncodeError, Mode, Origin, Protected, ReadPhase, Reason, Recorder,
    RegisteredLookup, Registry, SanitizedSnapshot, Scope, SecretSlot, Service, Setting,
    SnapshotReader, StartupMetadata, StartupSnapshotCell, State,
};
use serde_json::{json, Value};
use std::{env::VarError, ffi::OsString, sync::Arc};
use time::OffsetDateTime;
use uuid::Uuid;

fn metadata(id: u128) -> StartupMetadata {
    StartupMetadata::at("fixture", Uuid::from_u128(id), OffsetDateTime::UNIX_EPOCH).unwrap()
}

fn wire(recorder: Recorder) -> Value {
    serde_json::from_slice(recorder.freeze(metadata(0)).unwrap().bytes()).unwrap()
}

static FLAG: Setting<bool> = Setting::boolean("FLAG", Scope::Serve, ReadPhase::Startup);
static IMPOSTOR: Setting<bool> = Setting::boolean("FLAG", Scope::Serve, ReadPhase::Startup);
static DYNAMIC: Setting<SecretSlot> =
    Setting::secret_slot("dynamic.slot", Scope::Serve, ReadPhase::Startup)
        .deferred(Reason::Rotation);

#[test]
fn lookup_forwards_every_exact_name_result_and_read_observation() {
    let registry = Registry::new(
        Service::WebBuild,
        const { &[FLAG.descriptor(), DYNAMIC.descriptor()] },
    );
    let mut recorder = Recorder::new(registry, Mode::Execution);
    let mut arguments = Vec::new();
    let mut responses = [
        Err(VarError::NotPresent),
        Err(VarError::NotUnicode(OsString::from("synthetic-opaque"))),
        Ok(" first ".to_owned()),
        Ok(" second ".to_owned()),
    ]
    .into_iter();
    let mut lookup = RegisteredLookup::new(|name: &str| {
        arguments.push(name.to_owned());
        responses.next().unwrap()
    });
    assert_eq!(lookup.read(&FLAG, &mut recorder), Err(VarError::NotPresent));
    recorder.resolve(&FLAG, false, Origin::Default);
    assert_eq!(
        lookup.read(&FLAG, &mut recorder),
        Err(VarError::NotUnicode(OsString::from("synthetic-opaque")))
    );
    recorder.resolve(&FLAG, true, Origin::Env);
    assert_eq!(
        lookup.dynamic_secret(&DYNAMIC, " MiXeD synthetic ", &mut recorder),
        Ok(" first ".to_owned())
    );
    recorder.observe_dynamic_secret(&DYNAMIC, Origin::Env);
    assert_eq!(
        lookup.dynamic_secret(&DYNAMIC, " second synthetic ", &mut recorder),
        Ok(" second ".to_owned())
    );
    assert_eq!(
        arguments,
        ["FLAG", "FLAG", " MiXeD synthetic ", " second synthetic "]
    );

    let snapshot = wire(recorder);
    assert_eq!(
        snapshot["settings"][0],
        json!({
            "name": "FLAG", "kind": "bool", "state": "effective",
            "value": true, "source": "env", "redacted": false
        })
    );
    assert_eq!(
        snapshot["settings"][1],
        json!({
            "name": "dynamic.slot", "kind": "secret", "state": "deferred",
            "value": "[REDACTED]", "source": null, "redacted": true,
            "reason": "missing_observation"
        })
    );
    assert_eq!(
        snapshot["coverage"],
        json!({
            "unresolved_public": [],
            "errors": [{"name": "dynamic.slot", "code": "unresolved_read"}]
        })
    );
    assert_eq!(snapshot["hash_complete"], false);
}

#[test]
fn lookup_records_pending_before_calling_the_reader() {
    use std::panic::{catch_unwind, AssertUnwindSafe};

    let registry = Registry::new(
        Service::WebBuild,
        const { &[FLAG.descriptor(), DYNAMIC.descriptor()] },
    );
    let mut recorder = Recorder::new(registry, Mode::Execution);
    recorder.resolve(&FLAG, false, Origin::Default);
    recorder.observe_dynamic_secret(&DYNAMIC, Origin::SecretFile);
    fn failing_read(_: &str) {
        panic!("synthetic reader failure");
    }
    let mut lookup = RegisteredLookup::new(failing_read);
    assert!(catch_unwind(AssertUnwindSafe(|| lookup.read(&FLAG, &mut recorder))).is_err());
    assert!(catch_unwind(AssertUnwindSafe(|| {
        lookup.dynamic_secret(&DYNAMIC, " synthetic identifier ", &mut recorder)
    }))
    .is_err());
    assert_eq!(
        wire(recorder)["coverage"],
        json!({
            "unresolved_public": ["FLAG"],
            "errors": [
                {"name": "FLAG", "code": "unresolved_read"},
                {"name": "dynamic.slot", "code": "unresolved_read"}
            ]
        })
    );
}

#[test]
fn a_resolved_dynamic_slot_keeps_its_original_provenance() {
    let registry = Registry::new(Service::WebBuild, const { &[DYNAMIC.descriptor()] });
    let mut recorder = Recorder::new(registry, Mode::Execution);
    recorder.observe_dynamic_secret(
        &DYNAMIC,
        Origin::StandaloneOverride(BundleId::RepositoryRuntimeImages),
    );
    let snapshot = wire(recorder);
    assert_eq!(
        snapshot["settings"][0],
        json!({
            "name": "dynamic.slot", "kind": "secret", "state": "effective",
            "value": "[REDACTED]", "source": "standalone_override", "redacted": true,
            "via": "repository_runtime_images", "bundle": "CHRONO_REPOSITORY_RUNTIME_IMAGES"
        })
    );
}

#[test]
fn descriptor_identity_refuses_same_name_but_still_performs_the_read() {
    assert_eq!(FLAG.descriptor().name(), IMPOSTOR.descriptor().name());
    assert!(!std::ptr::eq(FLAG.descriptor(), IMPOSTOR.descriptor()));
    let registry = Registry::new(Service::WebBuild, const { &[FLAG.descriptor()] });
    let mut recorder = Recorder::new(registry, Mode::Execution);
    let mut lookup = RegisteredLookup::new(|name: &str| {
        assert_eq!(name, "FLAG");
        "exact return"
    });
    assert_eq!(lookup.read(&IMPOSTOR, &mut recorder), "exact return");
    recorder.resolve(&IMPOSTOR, true, Origin::Env);
    recorder.mark(&IMPOSTOR, State::Effective);
    recorder.resolve(&FLAG, false, Origin::Default);
    let snapshot = wire(recorder);
    assert_eq!(snapshot["settings"][0]["value"], false);
    assert_eq!(
        snapshot["coverage"],
        json!({"unresolved_public": [], "errors": [{"code": "unregistered"}]})
    );
    assert_eq!(snapshot["hash_complete"], false);
}

#[test]
fn ownership_reaches_the_last_handle_and_refuses_an_identical_impostor() {
    static OTHER: Setting<bool> = Setting::boolean("OTHER", Scope::Serve, ReadPhase::Startup);
    static LAST: Setting<bool> = Setting::boolean("LAST", Scope::Serve, ReadPhase::Startup);
    static LOOKALIKE: Setting<bool> = Setting::boolean("LAST", Scope::Serve, ReadPhase::Startup);
    let registry = Registry::new(
        Service::WebBuild,
        const { &[OTHER.descriptor(), FLAG.descriptor(), LAST.descriptor()] },
    );
    assert!(!std::ptr::eq(LAST.descriptor(), LOOKALIKE.descriptor()));
    let mut recorder = Recorder::new(registry, Mode::Execution);
    recorder.resolve(&OTHER, true, Origin::Default);
    recorder.resolve(&FLAG, true, Origin::Default);
    recorder.resolve(&LAST, false, Origin::Env);
    recorder.resolve(&LOOKALIKE, true, Origin::Env);
    let snapshot = wire(recorder);
    assert_eq!(
        snapshot["settings"][1],
        json!({
            "name": "LAST", "kind": "bool", "state": "effective",
            "value": false, "source": "env", "redacted": false
        })
    );
    assert_eq!(
        snapshot["coverage"],
        json!({"unresolved_public": [], "errors": [{"code": "unregistered"}]})
    );
}

#[test]
fn fresh_recorders_keep_their_own_mode_observations_and_errors() {
    let registry = Registry::new(Service::WebBuild, const { &[FLAG.descriptor()] });
    let mut used = Recorder::new(registry, Mode::Execution);
    used.resolve(&FLAG, true, Origin::Env);
    used.resolve(&IMPOSTOR, false, Origin::Default);

    let fresh = wire(Recorder::new(registry, Mode::BackendFree));
    assert_eq!(
        fresh["settings"],
        json!([{
            "name": "FLAG", "kind": "bool", "state": "deferred", "value": null,
            "source": null, "redacted": false, "reason": "missing_observation"
        }])
    );
    assert_eq!(
        fresh["coverage"],
        json!({
            "unresolved_public": ["FLAG"],
            "errors": [{"name": "FLAG", "code": "missing_observation"}]
        })
    );
    assert_eq!(fresh["hash_complete"], false);

    let build = wire(Recorder::new(registry, Mode::Build));
    assert_eq!(
        build["settings"],
        json!([{
            "name": "FLAG", "kind": "bool", "state": "not_applicable", "value": null,
            "source": null, "redacted": false, "reason": "outside_scope"
        }])
    );
    assert_eq!(
        build["coverage"],
        json!({"unresolved_public": [], "errors": []})
    );
    assert_eq!(build["hash_complete"], true);

    let used = wire(used);
    assert_eq!(used["settings"][0]["value"], true);
    assert_eq!(
        used["coverage"],
        json!({"unresolved_public": [], "errors": [{"code": "unregistered"}]})
    );
}

#[test]
fn repeated_claims_need_a_fresh_read_to_replace_value_or_origin() {
    let registry = Registry::new(Service::WebBuild, const { &[FLAG.descriptor()] });
    let mut recorder = Recorder::new(registry, Mode::Execution);
    recorder.resolve(&FLAG, false, Origin::Default);
    recorder.resolve(&FLAG, false, Origin::Default);
    assert!(recorder.freeze(metadata(0)).unwrap().hash_complete());

    let mut recorder = Recorder::new(registry, Mode::Execution);
    recorder.resolve(&FLAG, false, Origin::Default);
    recorder.resolve(&FLAG, false, Origin::Derived);
    recorder.resolve(&FLAG, true, Origin::Default);
    let snapshot = wire(recorder);
    assert_eq!(
        snapshot["settings"][0],
        json!({
            "name": "FLAG", "kind": "bool", "state": "effective",
            "value": false, "source": "default", "redacted": false
        })
    );
    assert_eq!(
        snapshot["coverage"]["errors"],
        json!([{"name": "FLAG", "code": "conflicting_observation"}])
    );

    let mut recorder = Recorder::new(registry, Mode::Execution);
    recorder.mark(&FLAG, State::IgnoredCompat(Reason::CompatibilityInput));
    recorder.mark(&FLAG, State::NotApplicable(Reason::CompatibilityInput));
    let snapshot = wire(recorder);
    assert_eq!(snapshot["settings"][0]["state"], "ignored_compat");
    assert_eq!(
        snapshot["coverage"]["errors"],
        json!([{"name": "FLAG", "code": "conflicting_observation"}])
    );

    let mut recorder = Recorder::new(registry, Mode::Execution);
    recorder.resolve(&FLAG, false, Origin::Default);
    RegisteredLookup::new(|_: &str| ()).read(&FLAG, &mut recorder);
    recorder.resolve(&FLAG, true, Origin::Derived);
    let snapshot = wire(recorder);
    assert_eq!(snapshot["settings"][0]["value"], true);
    assert_eq!(snapshot["settings"][0]["via"], "derived");
    assert_eq!(snapshot["hash_complete"], true);
}

#[test]
fn marking_has_exact_deferred_reason_and_never_asserts_effectiveness() {
    static LATE: Setting<bool> =
        Setting::boolean("LATE", Scope::Serve, ReadPhase::Startup).deferred(Reason::BackgroundRead);
    let registry = Registry::new(
        Service::WebBuild,
        const { &[FLAG.descriptor(), LATE.descriptor()] },
    );
    let mut recorder = Recorder::new(registry, Mode::Execution);
    recorder.resolve(&FLAG, true, Origin::Env);
    recorder.mark(&FLAG, State::Effective);
    recorder.mark(&FLAG, State::Deferred(Reason::BackgroundRead));
    recorder.mark(&LATE, State::Deferred(Reason::BackgroundRead));
    recorder.mark(&LATE, State::Deferred(Reason::RequestRead));
    let snapshot = wire(recorder);
    assert_eq!(snapshot["settings"][0]["value"], true);
    assert_eq!(
        snapshot["settings"][1],
        json!({
            "name": "LATE", "kind": "bool", "state": "deferred",
            "value": null, "source": null, "redacted": false, "reason": "background_read"
        })
    );
    assert_eq!(
        snapshot["coverage"],
        json!({
            "unresolved_public": ["LATE"],
            "errors": [
                {"name": "FLAG", "code": "invalid_state"},
                {"name": "LATE", "code": "invalid_state"}
            ]
        })
    );

    let mut recorder = Recorder::new(registry, Mode::Execution);
    recorder.mark(&FLAG, State::NotApplicable(Reason::ConditionDisabled));
    recorder.mark(&LATE, State::IgnoredCompat(Reason::CompatibilityInput));
    let snapshot = wire(recorder);
    assert_eq!(snapshot["settings"][0]["reason"], "condition_disabled");
    assert_eq!(snapshot["settings"][1]["state"], "ignored_compat");
    assert_eq!(snapshot["settings"][1]["reason"], "compatibility_input");
    assert_eq!(snapshot["hash_complete"], true);
}

#[test]
fn row_selection_prioritizes_scope_then_pending_then_saved_then_deferred() {
    static BUILD: Setting<bool> = Setting::boolean("BUILD", Scope::Build, ReadPhase::Build);
    static DEFER: Setting<bool> =
        Setting::boolean("DEFER", Scope::Serve, ReadPhase::Startup).deferred(Reason::Rotation);
    static SAVED: Setting<bool> =
        Setting::boolean("SAVED", Scope::Serve, ReadPhase::Startup).deferred(Reason::Rotation);
    static FALLBACK: Setting<bool> = Setting::boolean("FALLBACK", Scope::Serve, ReadPhase::Startup)
        .deferred(Reason::RequestRead);
    let registry = Registry::new(
        Service::WebBuild,
        const {
            &[
                SAVED.descriptor(),
                FLAG.descriptor(),
                FALLBACK.descriptor(),
                DEFER.descriptor(),
                BUILD.descriptor(),
            ]
        },
    );
    let mut recorder = Recorder::new(registry, Mode::Execution);
    let mut lookup = RegisteredLookup::new(|_: &str| ());
    recorder.resolve(&BUILD, true, Origin::Env);
    lookup.read(&BUILD, &mut recorder);
    recorder.resolve(&DEFER, true, Origin::Env);
    lookup.read(&DEFER, &mut recorder);
    recorder.mark(&SAVED, State::IgnoredCompat(Reason::StagingOnly));
    let snapshot = wire(recorder);
    let rows = snapshot["settings"].as_array().unwrap();
    assert_eq!(
        rows.iter().map(|row| &row["reason"]).collect::<Vec<_>>(),
        [
            &json!("outside_scope"),
            &json!("missing_observation"),
            &json!("request_read"),
            &json!("missing_observation"),
            &json!("staging_only"),
        ]
    );
    assert_eq!(
        snapshot["coverage"],
        json!({
            "unresolved_public": ["DEFER", "FALLBACK", "FLAG"],
            "errors": [
                {"name": "DEFER", "code": "unresolved_read"},
                {"name": "FLAG", "code": "missing_observation"}
            ]
        })
    );
}

#[test]
fn completeness_requires_neither_deferred_rows_nor_errors() {
    static LATE: Setting<bool> =
        Setting::boolean("LATE", Scope::Serve, ReadPhase::Startup).deferred(Reason::RequestRead);
    let registry = Registry::new(Service::WebBuild, const { &[LATE.descriptor()] });
    for (deferred, error) in [(true, false), (false, true), (true, true), (false, false)] {
        let mut recorder = Recorder::new(registry, Mode::Execution);
        if !deferred {
            recorder.mark(&LATE, State::NotApplicable(Reason::ConditionDisabled));
        }
        if error {
            recorder.resolve(&IMPOSTOR, false, Origin::Default);
        }
        let snapshot = wire(recorder);
        let unresolved = if deferred { json!(["LATE"]) } else { json!([]) };
        let errors = if error {
            json!([{"code": "unregistered"}])
        } else {
            json!([])
        };
        assert_eq!(snapshot["coverage"]["unresolved_public"], unresolved);
        assert_eq!(snapshot["coverage"]["errors"], errors);
        assert_eq!(snapshot["hash_complete"], !deferred && !error);
    }
}

#[test]
fn scope_matrix_keeps_every_mode_and_discards_out_of_scope_values() {
    static SERVE: Setting<bool> = Setting::boolean("SERVE", Scope::Serve, ReadPhase::Startup);
    static EXEC: Setting<bool> = Setting::boolean("EXEC", Scope::Execution, ReadPhase::Startup);
    static FREE: Setting<bool> = Setting::boolean("FREE", Scope::BackendFree, ReadPhase::Startup);
    static OPS: Setting<bool> =
        Setting::boolean("OPS", Scope::OperatorCommand, ReadPhase::OperatorCommand);
    static BUILD: Setting<bool> = Setting::boolean("BUILD", Scope::Build, ReadPhase::Build);
    let settings = [&BUILD, &EXEC, &FREE, &OPS, &SERVE];
    let registry = Registry::new(
        Service::WebBuild,
        const {
            &[
                SERVE.descriptor(),
                OPS.descriptor(),
                FREE.descriptor(),
                EXEC.descriptor(),
                BUILD.descriptor(),
            ]
        },
    );
    for (mode, mask) in [
        (Mode::Execution, [false, true, false, false, true]),
        (Mode::BackendFree, [false, false, true, false, true]),
        (Mode::OperatorCommand, [false, false, false, true, false]),
        (Mode::Build, [true, false, false, false, false]),
    ] {
        let mut recorder = Recorder::new(registry, mode);
        for setting in settings {
            recorder.resolve(setting, true, Origin::Env);
        }
        let snapshot = wire(recorder);
        let rows = snapshot["settings"].as_array().unwrap();
        assert_eq!(rows.len(), settings.len());
        for ((setting, expected), row) in settings.into_iter().zip(mask).zip(rows) {
            assert_eq!(row["name"], setting.descriptor().name());
            if expected {
                assert_eq!(row["state"], "effective");
                assert_eq!(row["value"], true);
                assert_eq!(row["source"], "env");
                assert!(row.get("reason").is_none());
            } else {
                assert_eq!(row["state"], "not_applicable");
                assert_eq!(row["value"], Value::Null);
                assert_eq!(row["source"], Value::Null);
                assert_eq!(row["reason"], "outside_scope");
            }
        }
        assert_eq!(
            snapshot["coverage"],
            json!({"unresolved_public": [], "errors": []})
        );
        assert_eq!(snapshot["hash_complete"], true);
    }
}

#[test]
fn canonical_domains_keep_literal_inputs_and_distinct_hashes() {
    static ALPHA: Setting<bool> = Setting::boolean("ALPHA", Scope::Serve, ReadPhase::Startup);
    static BUILD: Setting<bool> = Setting::boolean("BUILD", Scope::Build, ReadPhase::Build);
    static BUNDLE: Setting<Bundle> = Setting::bundle("BUNDLE", Scope::Serve, ReadPhase::Startup);
    static DISABLED: Setting<bool> =
        Setting::boolean("DISABLED", Scope::Serve, ReadPhase::Conditional);
    static LATE: Setting<bool> =
        Setting::boolean("LATE", Scope::Serve, ReadPhase::Startup).deferred(Reason::RequestRead);
    static OPAQUE: Setting<Protected> =
        Setting::protected("OPAQUE", Scope::Serve, ReadPhase::Startup);
    static RATIO: Setting<f64> = Setting::float64("RATIO", Scope::Serve, ReadPhase::Startup);
    static ZETA: Setting<i64> = Setting::integer("ZETA", Scope::Execution, ReadPhase::Startup)
        .with_dependencies(&["ALPHA"])
        .as_effect();

    let registry = Registry::new(
        Service::WebBuild,
        const {
            &[
                ZETA.descriptor(),
                RATIO.descriptor(),
                BUILD.descriptor(),
                BUNDLE.descriptor(),
                OPAQUE.descriptor(),
                DISABLED.descriptor(),
                ALPHA.descriptor(),
                LATE.descriptor(),
            ]
        },
    );
    let mut recorder = Recorder::new(registry, Mode::Execution);
    recorder.observe_secret(&OPAQUE, Origin::SecretFile);
    recorder.observe_bundle(&BUNDLE, Origin::FeatureBundle(BundleId::FeatureSwitches));
    recorder.resolve(
        &ZETA,
        19,
        Origin::StandaloneOverride(BundleId::RepositoryRuntimeImages),
    );
    recorder.resolve(&RATIO, f64::INFINITY, Origin::Default);
    recorder.mark(&DISABLED, State::NotApplicable(Reason::ConditionDisabled));
    recorder.resolve(&ALPHA, true, Origin::Env);
    let snapshot = wire(recorder);
    assert_eq!(snapshot["service"], "web-build");
    assert_eq!(
        snapshot["effective_hash"],
        "sha256:c7a6b9f50c4e39ed0f6489f088396d25f6115348daea6184a3dd210fce09754a"
    );
    assert_eq!(
        snapshot["fingerprint"],
        "sha256:566333bb08f1f15c42c5b48b6bc286e50fbee59a37bf750b79cb1b9a34681948"
    );
    assert_eq!(
        snapshot["registry_hash"],
        "sha256:6bd4eaf27da35be3bf316b0b4fba2347453bfde51ba9a14444b6767e1e8673b3"
    );
    let rows = snapshot["settings"].as_array().unwrap();
    let names: Vec<_> = rows
        .iter()
        .map(|row| row["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        ["ALPHA", "BUILD", "BUNDLE", "DISABLED", "LATE", "OPAQUE", "RATIO"]
    );
    assert_eq!(
        snapshot["effects"],
        json!([{
            "name": "ZETA", "kind": "integer", "state": "effective", "value": "19",
            "source": "standalone_override", "redacted": false,
            "via": "repository_runtime_images", "bundle": "CHRONO_REPOSITORY_RUNTIME_IMAGES",
            "depends_on": ["ALPHA"]
        }])
    );
    assert_eq!(
        snapshot["coverage"],
        json!({
            "unresolved_public": ["LATE", "RATIO"],
            "errors": [{"name": "RATIO", "code": "projection_refused"}]
        })
    );
    assert_eq!(snapshot["hash_complete"], false);
}

#[test]
fn empty_registry_publishes_literal_canonical_digests_and_payload() {
    let snapshot = Recorder::new(Registry::new(Service::WebBuild, &[]), Mode::Build)
        .freeze(metadata(0))
        .unwrap();
    let expected = concat!(
        r#"{"schema_version":1,"service":"web-build","build_revision":"unknown","#,
        r#""snapshot_id":"00000000-0000-0000-0000-000000000000","#,
        r#""captured_at":"1970-01-01T00:00:00Z","#,
        r#""registry_hash":"sha256:d8670281cff826dae4ce4aff84984d8bca9a80286721c875d6989a8794f9651d","#,
        r#""effective_hash":"sha256:09bf3dcc8fe6bb062a1797a420e9c6a30a9d9ff50b2d3d194e6fe5a80ca01d98","#,
        r#""fingerprint":"sha256:63864d012bb08c1542357912ceb2930c33a56d81079ebdd1044ff825041169ad","#,
        r#""hash_complete":true,"coverage":{"unresolved_public":[],"errors":[]},"#,
        r#""settings":[],"effects":[]}"#,
    );
    assert_eq!(snapshot.bytes(), expected.as_bytes());
    let event = [
        br#"{"event":"effective_config","level":"INFO","target":"cma_effective_config","payload":"#
            .as_slice(),
        expected.as_bytes(),
        b"}\n",
    ]
    .concat();
    assert_eq!(snapshot.event_line(), event);
    assert!(snapshot.hash_complete());
}

#[test]
fn empty_registry_keeps_distinct_digests_for_each_service() {
    for (service, tag, registry_hash, effective_hash, fingerprint) in [
        (
            Service::AgentManager,
            "agent-manager",
            "sha256:b8373645198c5a926d44f499e3ea5dc1dda3a97b98a2d516e418707e8a9a3162",
            "sha256:26156feb49bb902d3e5bf1ad65fd403ab18e51e351a69a0054e048dad051b7d0",
            "sha256:6fca4a4438fc9f95bacd23e5dcc65d4fa36d5494b9af907de377419af64387a3",
        ),
        (
            Service::EventGateway,
            "event-gateway",
            "sha256:6fcf2d529cf406fe760b2339848ed688f46f8697568c4e46588b19d0b28e6f63",
            "sha256:616d69173931d998e8aba1a0647245d533654bf71526c600699de3f8b3b0d35a",
            "sha256:e2c4671b9ef657ed9c3c60895c72b5afa739c804e78bac7d718e759d1de61ff2",
        ),
        (
            Service::WebBuild,
            "web-build",
            "sha256:d8670281cff826dae4ce4aff84984d8bca9a80286721c875d6989a8794f9651d",
            "sha256:09bf3dcc8fe6bb062a1797a420e9c6a30a9d9ff50b2d3d194e6fe5a80ca01d98",
            "sha256:63864d012bb08c1542357912ceb2930c33a56d81079ebdd1044ff825041169ad",
        ),
    ] {
        let snapshot = wire(Recorder::new(Registry::new(service, &[]), Mode::Build));
        assert_eq!(snapshot["service"], tag);
        assert_eq!(snapshot["schema_version"], 1);
        assert_eq!(snapshot["registry_hash"], registry_hash, "{tag}");
        assert_eq!(snapshot["effective_hash"], effective_hash, "{tag}");
        assert_eq!(snapshot["fingerprint"], fingerprint, "{tag}");
    }
}

#[test]
fn inventory_fingerprint_interleaves_effects_with_settings_before_partition() {
    static FIRST: Setting<bool> =
        Setting::boolean("A_EFFECT", Scope::Serve, ReadPhase::Startup).as_effect();
    static MIDDLE: Setting<bool> = Setting::boolean("M_SETTING", Scope::Serve, ReadPhase::Startup);
    static LAST: Setting<i64> =
        Setting::integer("Z_EFFECT", Scope::Serve, ReadPhase::Startup).as_effect();
    let registry = Registry::new(
        Service::WebBuild,
        const { &[LAST.descriptor(), FIRST.descriptor(), MIDDLE.descriptor()] },
    );
    let mut recorder = Recorder::new(registry, Mode::Execution);
    recorder.resolve(&MIDDLE, true, Origin::Env);
    recorder.resolve(&LAST, -27, Origin::Default);
    recorder.resolve(&FIRST, false, Origin::Default);
    let snapshot = wire(recorder);
    assert_eq!(
        snapshot["fingerprint"],
        "sha256:7aa79d5346ba70cc72f965169ac24aafd9ab714a1a352eea3995fd21c4ed4058"
    );
    assert_eq!(snapshot["settings"].as_array().unwrap().len(), 1);
    assert_eq!(snapshot["settings"][0]["name"], "M_SETTING");
    assert_eq!(snapshot["effects"].as_array().unwrap().len(), 2);
    assert_eq!(snapshot["effects"][0]["name"], "A_EFFECT");
    assert_eq!(snapshot["effects"][1]["name"], "Z_EFFECT");
}

#[test]
fn registry_self_edges_fail_and_dependency_order_stays_literal() {
    static SELF: Setting<bool> =
        Setting::boolean("SELF", Scope::Serve, ReadPhase::Startup).with_dependencies(&["SELF"]);
    static A: Setting<bool> = Setting::boolean("A", Scope::Serve, ReadPhase::Startup);
    static B: Setting<bool> = Setting::boolean("B", Scope::Serve, ReadPhase::Startup);
    static SAME_NAME: Setting<bool> = Setting::boolean("A", Scope::Build, ReadPhase::Build);
    static C: Setting<bool> =
        Setting::boolean("C", Scope::Serve, ReadPhase::Startup).with_dependencies(&["B", "A", "B"]);
    static EXACT: Setting<bool> =
        Setting::boolean("D", Scope::Serve, ReadPhase::Startup).with_dependencies(&["a"]);
    assert!(!std::ptr::eq(A.descriptor(), SAME_NAME.descriptor()));
    for table in [
        const { &[SELF.descriptor()] as &[_] },
        const { &[C.descriptor(), A.descriptor()] as &[_] },
        const { &[A.descriptor(), A.descriptor()] as &[_] },
        const { &[A.descriptor(), SAME_NAME.descriptor()] as &[_] },
        const { &[EXACT.descriptor(), A.descriptor()] as &[_] },
    ] {
        let invalid = Registry::new(Service::WebBuild, table);
        assert_eq!(
            invalid.max_snapshot_bytes(),
            Err(EncodeError::InvalidRegistry)
        );
        assert_eq!(
            Recorder::new(invalid, Mode::Execution)
                .freeze(metadata(0))
                .err(),
            Some(EncodeError::InvalidRegistry)
        );
    }
    let registry = Registry::new(
        Service::WebBuild,
        const { &[C.descriptor(), A.descriptor(), B.descriptor()] },
    );
    assert_eq!(registry.max_snapshot_bytes(), Ok(1804));
    let mut recorder = Recorder::new(registry, Mode::Execution);
    for setting in [&A, &B, &C] {
        recorder.resolve(setting, true, Origin::Default);
    }
    assert_eq!(
        wire(recorder)["settings"][2]["depends_on"],
        json!(["B", "A", "B"])
    );
}

#[test]
fn snapshot_installation_returns_the_original_bytes_and_first_identity() {
    fn snapshot(id: u128) -> SanitizedSnapshot {
        Recorder::new(Registry::new(Service::WebBuild, &[]), Mode::Build)
            .freeze(metadata(id))
            .unwrap()
    }

    let cell = const { StartupSnapshotCell::new() };
    let other = const { StartupSnapshotCell::new() };
    let reader: &dyn SnapshotReader = &cell;
    let other_reader: &dyn SnapshotReader = &other;
    assert!(reader.startup_snapshot().is_none());
    assert!(other_reader.startup_snapshot().is_none());
    let first = snapshot(1);
    let first_bytes = first.bytes().to_vec();
    let mut expected =
        br#"{"event":"effective_config","level":"INFO","target":"cma_effective_config","payload":"#
            .to_vec();
    expected.extend_from_slice(first.bytes());
    expected.extend_from_slice(b"}\n");
    assert_eq!(first.event_line(), expected);

    let winner = cell.install(first).unwrap();
    assert!(other_reader.startup_snapshot().is_none());
    let before_retry = reader.startup_snapshot().unwrap();
    assert!(Arc::ptr_eq(&winner, &before_retry));
    let identical = snapshot(1);
    assert_eq!(identical.bytes(), first_bytes.as_slice());
    assert!(cell.install(identical).is_none());
    assert!(cell.install(snapshot(2)).is_none());
    let retained = reader.startup_snapshot().unwrap();
    assert!(Arc::ptr_eq(&winner, &retained));
    assert_eq!(retained.bytes(), first_bytes.as_slice());
    assert_eq!(retained.event_line(), expected);
    assert_eq!(
        serde_json::from_slice::<Value>(retained.bytes()).unwrap()["snapshot_id"],
        "00000000-0000-0000-0000-000000000001"
    );
    let other_winner = other.install(snapshot(3)).unwrap();
    assert!(Arc::ptr_eq(
        &other_winner,
        &other_reader.startup_snapshot().unwrap()
    ));
    assert!(!Arc::ptr_eq(&retained, &other_winner));
    drop((winner, before_retry, retained));
    let readback = reader.startup_snapshot().unwrap();
    drop(cell);
    assert_eq!(readback.bytes(), first_bytes.as_slice());
}

#[test]
fn concurrent_installers_share_one_published_snapshot() {
    use std::{sync::Barrier, thread};

    let cell = StartupSnapshotCell::default();
    assert!(cell.startup_snapshot().is_none());
    let start = Barrier::new(2);
    let snapshot = |id| {
        let recorder = Recorder::new(Registry::new(Service::WebBuild, &[]), Mode::Build);
        recorder.freeze(metadata(id)).unwrap()
    };
    let first_snapshot = snapshot(1);
    let second_snapshot = snapshot(2);
    let first_bytes = first_snapshot.bytes().to_vec();
    let second_bytes = second_snapshot.bytes().to_vec();
    let install = |snapshot| {
        start.wait();
        cell.install(snapshot)
    };
    thread::scope(|scope| {
        let install = &install;
        let first = scope.spawn(move || install(first_snapshot));
        let second = scope.spawn(move || install(second_snapshot));
        let (winner, expected) = match (first.join().unwrap(), second.join().unwrap()) {
            (Some(winner), None) => (winner, first_bytes),
            (None, Some(winner)) => (winner, second_bytes),
            _ => panic!("expected exactly one installer to receive the published snapshot"),
        };
        let retained = cell.startup_snapshot().unwrap();
        assert!(Arc::ptr_eq(&winner, &retained));
        assert_eq!(retained.bytes(), expected.as_slice());
    });
}

#[test]
fn current_metadata_captures_a_fresh_installation_identity() {
    let revision = "aA09fFeB".repeat(5);
    let registry = Registry::new(Service::WebBuild, &[]);
    let capture = || {
        let before = OffsetDateTime::now_utc();
        let metadata = StartupMetadata::current(&revision).unwrap();
        let after = OffsetDateTime::now_utc();
        let snapshot = Recorder::new(registry, Mode::Build)
            .freeze(metadata)
            .unwrap();
        let wire: Value = serde_json::from_slice(snapshot.bytes()).unwrap();
        let id = Uuid::parse_str(wire["snapshot_id"].as_str().unwrap()).unwrap();
        let captured_at = OffsetDateTime::parse(
            wire["captured_at"].as_str().unwrap(),
            &time::format_description::well_known::Rfc3339,
        )
        .unwrap();
        assert_eq!(id.get_version_num(), 4);
        assert_eq!(wire["build_revision"], "aa09ffeb".repeat(5));
        assert_eq!(captured_at.offset(), time::UtcOffset::UTC);
        assert!(before.min(after) <= captured_at && captured_at <= before.max(after));
        id
    };
    assert_ne!(capture(), capture());
}

#[test]
fn projection_refusals_distinguish_missing_value_and_protected_input() {
    static REFUSED: Setting<f64> =
        Setting::float64("PUBLIC_RATIO", Scope::Serve, ReadPhase::Startup);
    static MASKED: Setting<f64> =
        Setting::float64("MiXeD_CrEdEnTiAl", Scope::Serve, ReadPhase::Startup);
    static OPTIONAL: Setting<Option<u64>> =
        Setting::optional_unsigned("OPTIONAL", Scope::Serve, ReadPhase::Startup);
    static PROTECTED_BUNDLE: Setting<Bundle> =
        Setting::bundle("SYNTHETIC_TOKEN_BUNDLE", Scope::Serve, ReadPhase::Startup);
    let registry = Registry::new(
        Service::WebBuild,
        const {
            &[
                REFUSED.descriptor(),
                MASKED.descriptor(),
                FLAG.descriptor(),
                OPTIONAL.descriptor(),
                PROTECTED_BUNDLE.descriptor(),
            ]
        },
    );
    let mut recorder = Recorder::new(registry, Mode::Execution);
    recorder.mark(&FLAG, State::NotApplicable(Reason::ConditionDisabled));
    recorder.resolve(&REFUSED, f64::NAN, Origin::Env);
    recorder.resolve(&MASKED, f64::NAN, Origin::Env);
    recorder.resolve(&OPTIONAL, None, Origin::Env);
    recorder.observe_bundle(&PROTECTED_BUNDLE, Origin::Default);
    let snapshot = wire(recorder);
    assert_eq!(
        snapshot["settings"],
        json!([
            {
                "name": "FLAG", "kind": "bool", "state": "not_applicable",
                "source": null, "value": null, "redacted": false, "reason": "condition_disabled"
            },
            {
                "name": "MiXeD_CrEdEnTiAl", "kind": "secret", "state": "effective",
                "source": "env", "value": "[REDACTED]", "redacted": true
            },
            {
                "name": "OPTIONAL", "kind": "optional_integer", "state": "effective",
                "source": "env", "value": null, "redacted": false
            },
            {
                "name": "PUBLIC_RATIO", "kind": "f64", "state": "effective",
                "source": "env", "value": "[REDACTED]", "redacted": true
            },
            {
                "name": "SYNTHETIC_TOKEN_BUNDLE", "kind": "secret", "state": "effective",
                "source": "default", "value": "[REDACTED]", "redacted": true
            }
        ])
    );
    assert_eq!(
        snapshot["coverage"],
        json!({
            "unresolved_public": ["PUBLIC_RATIO"],
            "errors": [{"name": "PUBLIC_RATIO", "code": "projection_refused"}]
        })
    );
}

#[test]
fn registry_budget_preserves_the_exact_limit() {
    static A: Setting<bool> = Setting::boolean("A", Scope::Serve, ReadPhase::Startup);
    static AT_LIMIT: Setting<bool> =
        Setting::boolean("B", Scope::Serve, ReadPhase::Startup).with_dependencies(&["A"; 48_768]);
    static OVER_LIMIT: Setting<bool> =
        Setting::boolean("B", Scope::Serve, ReadPhase::Startup).with_dependencies(&["A"; 48_769]);
    let at_limit = Registry::new(
        Service::WebBuild,
        const { &[A.descriptor(), AT_LIMIT.descriptor()] },
    );
    let over_limit = Registry::new(
        Service::WebBuild,
        const { &[A.descriptor(), OVER_LIMIT.descriptor()] },
    );
    let invalid_over_limit = Registry::new(
        Service::WebBuild,
        const { &[AT_LIMIT.descriptor(), OVER_LIMIT.descriptor()] },
    );

    assert_eq!(cma_effective_config::MAX_SNAPSHOT_BYTES, 196_608);
    assert_eq!(at_limit.max_snapshot_bytes(), Ok(196_608));
    assert_eq!(
        over_limit.max_snapshot_bytes(),
        Err(EncodeError::RegistryTooLarge)
    );
    assert_eq!(
        invalid_over_limit.max_snapshot_bytes(),
        Err(EncodeError::InvalidRegistry)
    );
    let mut recorder = Recorder::new(at_limit, Mode::Execution);
    recorder.resolve(&A, false, Origin::Default);
    recorder.resolve(&AT_LIMIT, true, Origin::Env);
    let snapshot = recorder.freeze(metadata(0)).unwrap();
    assert!(snapshot.hash_complete());
    assert!(snapshot.event_line().len() <= 196_608);
}

#[test]
fn registry_budget_keeps_the_value_kind_allowances() {
    use cma_effective_config::{HttpOrigin, HttpOriginList};

    static SINGLE: Setting<HttpOrigin> =
        Setting::http_origin("ONE", Scope::Serve, ReadPhase::Startup);
    static LIST: Setting<HttpOriginList> =
        Setting::http_origins("LIST", Scope::Serve, ReadPhase::Startup);
    static PROTECTED_LIST: Setting<HttpOriginList> =
        Setting::http_origins("LIST_FILE", Scope::Serve, ReadPhase::Startup);
    let cases = [
        (const { &[FLAG.descriptor()] as &[_] }, 1286),
        (const { &[SINGLE.descriptor()] as &[_] }, 1506),
        (const { &[LIST.descriptor()] as &[_] }, 3324),
        (const { &[PROTECTED_LIST.descriptor()] as &[_] }, 1278),
    ];
    for (descriptors, expected) in cases {
        let registry = Registry::new(Service::WebBuild, descriptors);
        assert_eq!(registry.max_snapshot_bytes(), Ok(expected));
    }
}

#[test]
fn encoded_coverage_is_bounded_after_the_registry_budget() {
    let settings: Vec<&'static Setting<f64>> = (0..239)
        .map(|index| {
            let suffix = if index < 237 { 85 } else { 92 };
            let name = Box::leak(format!("R{index:04}{}", "X".repeat(suffix)).into_boxed_str());
            &*Box::leak(Box::new(Setting::float64(
                name,
                Scope::Serve,
                ReadPhase::Startup,
            )))
        })
        .collect();

    // The coverage rows stay identical. Only the last, resolved row's name grows.
    for (name_length, budget, expected_size) in [
        (82, 104_957, Some(196_607)),
        (83, 104_959, Some(196_608)),
        (84, 104_961, None),
    ] {
        let tail_name = Box::leak("Z".repeat(name_length).into_boxed_str());
        let tail: &'static Setting<bool> = Box::leak(Box::new(Setting::boolean(
            tail_name,
            Scope::Serve,
            ReadPhase::Startup,
        )));
        let descriptors = settings
            .iter()
            .map(|setting| setting.descriptor())
            .chain([tail.descriptor()])
            .collect::<Vec<_>>();
        let registry = Registry::new(Service::WebBuild, Box::leak(descriptors.into_boxed_slice()));
        assert_eq!(registry.max_snapshot_bytes(), Ok(budget));

        let mut recorder = Recorder::new(registry, Mode::Execution);
        let mut lookup = RegisteredLookup::new(|_: &str| ());
        for &setting in &settings {
            recorder.resolve(setting, f64::INFINITY, Origin::Env);
            recorder.resolve(setting, 1.0, Origin::Env);
            lookup.read(setting, &mut recorder);
            recorder.mark(setting, State::Effective);
        }
        recorder.resolve(tail, true, Origin::Env);
        let result = recorder.freeze(metadata(0));
        if let Some(expected_size) = expected_size {
            let snapshot = result.unwrap();
            let line = snapshot.event_line();
            let prefix: &[u8] =
                br#"{"event":"effective_config","level":"INFO","target":"cma_effective_config","payload":"#;
            assert_eq!(line.len(), expected_size);
            assert_eq!(
                line.strip_prefix(prefix)
                    .and_then(|bytes| bytes.strip_suffix(b"}\n")),
                Some(snapshot.bytes())
            );
            let wire: Value = serde_json::from_slice(snapshot.bytes()).unwrap();
            let errors = wire["coverage"]["errors"].as_array().unwrap();
            let first = format!("R0000{}", "X".repeat(85));
            assert_eq!(errors.len(), 956);
            assert_eq!(
                &errors[..4],
                &[
                    json!({"name": first, "code": "unresolved_read"}),
                    json!({"name": first, "code": "conflicting_observation"}),
                    json!({"name": first, "code": "projection_refused"}),
                    json!({"name": first, "code": "invalid_state"}),
                ]
            );
        } else {
            assert_eq!(result.err(), Some(EncodeError::SnapshotTooLarge));
        }
    }
}

#[test]
fn descriptor_protection_keeps_the_original_name_rules() {
    static EXPLICIT: Setting<Protected> =
        Setting::protected("NEUTRAL", Scope::Serve, ReadPhase::Startup);
    let registry = Registry::new(Service::WebBuild, const { &[EXPLICIT.descriptor()] });
    let mut recorder = Recorder::new(registry, Mode::Execution);
    recorder.observe_secret(&EXPLICIT, Origin::Env);
    let snapshot = wire(recorder);
    assert_eq!(snapshot["settings"][0]["value"], "[REDACTED]");
    assert_eq!(
        snapshot["coverage"],
        json!({"unresolved_public": [], "errors": []})
    );
    assert_eq!(snapshot["hash_complete"], true);

    for (name, protected) in [
        ("NAME_SeCrEt_MID", true),
        ("NAME_ToKeN_MID", true),
        ("NAME_KeY_MID", true),
        ("NAME_CrEdEnTiAl_MID", true),
        ("NAME_PaSsWoRd_MID", true),
        ("NAME_PaSsWd_MID", true),
        ("NAME_AuThOrIzAtIoN_MID", true),
        ("NAME_PrIvAtE_MID", true),
        ("NAME_CeRtIfIcAtE_MID", true),
        ("SYNTHETIC_fIlE", true),
        ("SYNTHETIC_fIlE_EXTRA", false),
        ("SYNTHETIC.FILE", false),
        ("SYNTHETIC-TO-KEN", false),
    ] {
        let setting = Box::leak(Box::new(Setting::boolean(
            name,
            Scope::Serve,
            ReadPhase::Startup,
        )));
        let registry = Registry::new(
            Service::WebBuild,
            Box::leak(Box::new([setting.descriptor()])),
        );
        let mut recorder = Recorder::new(registry, Mode::Execution);
        recorder.resolve(setting, true, Origin::Env);
        let snapshot = wire(recorder);
        let row = &snapshot["settings"][0];
        assert_eq!(row["name"], name);
        assert_eq!(row["redacted"], protected, "{name}");
        assert_eq!(
            row["value"],
            if protected {
                json!("[REDACTED]")
            } else {
                json!(true)
            },
            "{name}"
        );
        assert_eq!(snapshot["hash_complete"], true);
    }
}

#[test]
fn all_origins_keep_their_exact_source_via_and_bundle_fields() {
    let registry = Registry::new(Service::WebBuild, const { &[FLAG.descriptor()] });
    for (origin, source, via, bundle) in [
        (Origin::Default, "default", None, None),
        (Origin::Env, "env", None, None),
        (Origin::Derived, "default", Some("derived"), None),
        (Origin::SecretFile, "env", Some("secret_file"), None),
        (
            Origin::FeatureBundle(BundleId::FeatureSwitches),
            "feature_bundle",
            Some("feature_switches"),
            Some("CHRONO_FEATURE_SWITCHES"),
        ),
        (
            Origin::FeatureBundle(BundleId::RepositoryRuntimeImages),
            "feature_bundle",
            Some("repository_runtime_images"),
            Some("CHRONO_REPOSITORY_RUNTIME_IMAGES"),
        ),
        (
            Origin::StandaloneOverride(BundleId::FeatureSwitches),
            "standalone_override",
            Some("feature_switches"),
            Some("CHRONO_FEATURE_SWITCHES"),
        ),
        (
            Origin::StandaloneOverride(BundleId::RepositoryRuntimeImages),
            "standalone_override",
            Some("repository_runtime_images"),
            Some("CHRONO_REPOSITORY_RUNTIME_IMAGES"),
        ),
    ] {
        let mut recorder = Recorder::new(registry, Mode::Execution);
        recorder.resolve(&FLAG, false, origin);
        let snapshot = wire(recorder);
        let row = &snapshot["settings"][0];
        assert_eq!(row["source"], source);
        assert_eq!(row.get("via").and_then(Value::as_str), via);
        assert_eq!(row.get("bundle").and_then(Value::as_str), bundle);
        assert_eq!(row.get("via").is_some(), via.is_some());
        assert_eq!(row.get("bundle").is_some(), bundle.is_some());
        assert!(row.get("reason").is_none());
    }
}

#[test]
fn process_readers_keep_present_and_absent_results() {
    use cma_effective_config::ProcessEnv;
    use std::process::Command;

    const CHILD: &str = "CMA_CONFIG_SYNTHETIC_BOUNDARY_CHILD";
    const TEXT: &str = "CMA_CONFIG_SYNTHETIC_BOUNDARY_TEXT";
    const RAW: &str = "CMA_CONFIG_SYNTHETIC_BOUNDARY_RAW";
    const EMPTY: &str = "CMA_CONFIG_SYNTHETIC_BOUNDARY_EMPTY";
    const ABSENT: &str = "CMA_CONFIG_SYNTHETIC_BOUNDARY_ABSENT";
    static TEXT_SETTING: Setting<bool> = Setting::boolean(TEXT, Scope::Serve, ReadPhase::Startup);
    static RAW_SETTING: Setting<bool> = Setting::boolean(RAW, Scope::Serve, ReadPhase::Startup);
    static EMPTY_SETTING: Setting<bool> = Setting::boolean(EMPTY, Scope::Serve, ReadPhase::Startup);
    static ABSENT_SETTING: Setting<bool> =
        Setting::boolean(ABSENT, Scope::Serve, ReadPhase::Startup);
    let text = " MiXeD synthetic ";
    #[cfg(unix)]
    let raw = {
        use std::os::unix::ffi::OsStringExt;
        OsString::from_vec(vec![b'A', 0xff, b'Z'])
    };
    #[cfg(not(unix))]
    let raw = OsString::from(" synthetic native ");

    if std::env::var_os(CHILD).as_deref() != Some(std::ffi::OsStr::new("1")) {
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "observation::process_readers_keep_present_and_absent_results",
            ])
            .env(CHILD, "1")
            .env(TEXT, text)
            .env(RAW, raw)
            .env(EMPTY, "")
            .env_remove(ABSENT)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "child reader assertions failed:\n{}",
            String::from_utf8_lossy(&output.stdout)
        );
        assert!(String::from_utf8(output.stdout)
            .unwrap()
            .contains("1 passed"));
        return;
    }

    let registry = Registry::new(
        Service::WebBuild,
        const {
            &[
                TEXT_SETTING.descriptor(),
                RAW_SETTING.descriptor(),
                EMPTY_SETTING.descriptor(),
                ABSENT_SETTING.descriptor(),
            ]
        },
    );
    let mut unicode_recorder = Recorder::new(registry, Mode::Execution);
    let mut native_recorder = Recorder::new(registry, Mode::Execution);
    let mut unicode = ProcessEnv::unicode();
    let mut native = ProcessEnv::native();
    assert_eq!(
        unicode.read(&TEXT_SETTING, &mut unicode_recorder),
        Ok(text.to_owned())
    );
    assert_eq!(
        native.read(&TEXT_SETTING, &mut native_recorder),
        Some(OsString::from(text))
    );
    assert_eq!(
        unicode.read(&EMPTY_SETTING, &mut unicode_recorder),
        Ok(String::new())
    );
    assert_eq!(
        native.read(&EMPTY_SETTING, &mut native_recorder),
        Some(OsString::new())
    );
    assert_eq!(
        unicode.read(&ABSENT_SETTING, &mut unicode_recorder),
        Err(VarError::NotPresent)
    );
    assert_eq!(native.read(&ABSENT_SETTING, &mut native_recorder), None);
    assert_eq!(
        native.read(&RAW_SETTING, &mut native_recorder),
        Some(raw.clone())
    );
    #[cfg(unix)]
    assert_eq!(
        unicode.read(&RAW_SETTING, &mut unicode_recorder),
        Err(VarError::NotUnicode(raw))
    );
    #[cfg(not(unix))]
    assert_eq!(
        unicode.read(&RAW_SETTING, &mut unicode_recorder),
        Ok(raw.into_string().unwrap())
    );

    for recorder in [native_recorder, unicode_recorder] {
        let snapshot = wire(recorder);
        assert_eq!(
            snapshot["coverage"],
            json!({
                "unresolved_public": [ABSENT, EMPTY, RAW, TEXT],
                "errors": [
                    {"name": ABSENT, "code": "unresolved_read"},
                    {"name": EMPTY, "code": "unresolved_read"},
                    {"name": RAW, "code": "unresolved_read"},
                    {"name": TEXT, "code": "unresolved_read"}
                ]
            })
        );
    }
}
