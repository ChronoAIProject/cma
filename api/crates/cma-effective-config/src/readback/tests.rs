use super::*;
use crate::{Mode, Origin, ReadPhase, Recorder, Registry, Service, Setting, StartupMetadata};
use cma_runtime_policy::{
    OperationPolicy, Revision, SnapshotCell, SnapshotVersion, ValidatedSnapshot,
};
use serde_json::{json, Value};

static SECRET: Setting<crate::Protected> =
    Setting::protected("FIXTURE_SECRET", crate::Scope::Serve, ReadPhase::Startup);

fn snapshot() -> SanitizedSnapshot {
    static SETTINGS: &[&crate::Descriptor] = &[SECRET.descriptor()];
    let mut recorder = Recorder::new(
        Registry::new(Service::EventGateway, SETTINGS),
        Mode::Execution,
    );
    recorder.observe_secret(&SECRET, Origin::Env);
    recorder
        .freeze(StartupMetadata::current("").unwrap())
        .unwrap()
}

fn readback(
    process: &ReadbackProcess,
    startup: &SanitizedSnapshot,
    cell: &dyn RuntimePolicyReader,
    now: Instant,
) -> Value {
    let wall = OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap();
    let bytes = process.encode_at(startup, cell, now, wall).unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

fn platform_version(epoch: Uuid, revision: i64, outbound: bool) -> ValidatedSnapshot {
    let scope = Scope::EventGateway;
    let mut values = RegistryV1::defaults(scope);
    values.insert(RuntimeSwitchKey::OutboundMessages, outbound);
    ValidatedSnapshot::from_effective(
        SnapshotVersion::v1(epoch, Revision::new(revision).unwrap()),
        scope,
        values,
    )
    .unwrap()
}

fn outbound(value: &Value) -> &Value {
    value["readback_v1"]["runtime"]["values"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["key"] == RuntimeSwitchKey::OutboundMessages.spec().name)
        .unwrap()
}

#[test]
fn gate_is_strict_and_defaults_off() {
    assert_eq!(parse_gate(Err(VarError::NotPresent)), Some(false));
    assert_eq!(parse_gate(Ok("true".into())), Some(true));
    assert_eq!(parse_gate(Ok("false".into())), Some(false));
    for input in ["TRUE", " true", "", "1"] {
        assert_eq!(parse_gate(Ok(input.into())), None);
    }
    assert_eq!(
        parse_gate(Err(VarError::NotUnicode("fixture".into()))),
        None
    );
}

#[test]
fn process_and_startup_identities_are_distinct_from_digests() {
    let now = Instant::now();
    let scope = Scope::EventGateway;
    let first = ReadbackProcess::new(scope, now);
    let restarted = ReadbackProcess::new(scope, now);
    let startup = snapshot();
    let other_startup = snapshot();
    let environment = SnapshotCell::environment(scope, RegistryV1::defaults(scope)).unwrap();
    let a = readback(&first, &startup, &environment, now);
    let b = readback(
        &restarted,
        &other_startup,
        &environment,
        now + Duration::from_secs(60),
    );
    let ar = &a["readback_v1"];
    let br = &b["readback_v1"];
    assert_ne!(ar["process_instance"], br["process_instance"]);
    assert_ne!(ar["startup_snapshot_id"], br["startup_snapshot_id"]);
    assert_eq!(ar["startup_snapshot_id"], a["snapshot_id"]);
    assert_eq!(
        ar["deployment"],
        json!({"generation": null, "binding": "unknown"})
    );
    assert_eq!(ar["runtime"]["source"], "environment");
    assert_eq!(br["runtime"]["freshness"], "environment");
    assert_eq!(br["process_uptime_ms"], 60_000);
    assert_eq!(br["runtime"]["version"], Value::Null);
    assert_eq!(br["runtime"]["source_age_ms"], Value::Null);
    assert_eq!(
        ar["runtime"]["effective_digest"],
        br["runtime"]["effective_digest"]
    );
    assert_eq!(ar["startup"]["digest"], br["startup"]["digest"]);
    assert_eq!(ar["startup"]["digest"], a["effective_hash"]);
    assert_eq!(ar["startup"]["coverage"], a["coverage"]);
    assert_ne!(ar["catalog_digest"], ar["runtime"]["effective_digest"]);
    assert_ne!(ar["catalog_digest"], ar["startup"]["digest"]);
    assert_ne!(ar["runtime"]["effective_digest"], ar["startup"]["digest"]);
    assert_eq!(a["settings"][0]["value"], "[REDACTED]");
    assert_eq!(ar["runtime"]["values"].as_array().unwrap().len(), 3);
    assert_eq!(outbound(&a)["decision"], "allowed");
}

#[test]
fn agent_manager_projects_only_its_consumed_keys() {
    let now = Instant::now();
    let scope = Scope::AgentManager;
    let process = ReadbackProcess::new(scope, now);
    let cell = SnapshotCell::environment(scope, RegistryV1::defaults(scope)).unwrap();
    let value = readback(&process, &snapshot(), &cell, now);
    let runtime = &value["readback_v1"]["runtime"];
    let values = runtime["values"].as_array().unwrap();
    assert_eq!(values.len(), 10);
    for row in values {
        assert!(row["key"].as_str().unwrap().starts_with("CHRONO_"));
        assert_eq!(row["decision"], "not_applicable");
    }
    assert_eq!(
        value["readback_v1"]["coverage"]["complete_for_keys"]
            .as_array()
            .unwrap()
            .len(),
        10
    );
}

#[test]
fn an_update_after_capture_cannot_split_the_revision_and_values() {
    let now = Instant::now();
    let epoch = Uuid::new_v4();
    let startup = snapshot();
    let process = ReadbackProcess::new(Scope::EventGateway, now);
    let cell = SnapshotCell::platform(Scope::EventGateway);
    cell.install(platform_version(epoch, 1, true), now, Duration::ZERO)
        .unwrap();
    struct UpdateAfterCapture<'a>(&'a SnapshotCell, Uuid);
    impl RuntimePolicyReader for UpdateAfterCapture<'_> {
        fn for_operation(&self, now: Instant) -> OperationPolicy {
            let capture = self.0.for_operation(now);
            self.0
                .install(platform_version(self.1, 2, false), now, Duration::ZERO)
                .unwrap();
            capture
        }
    }
    let captured = readback(&process, &startup, &UpdateAfterCapture(&cell, epoch), now);
    let updated = readback(&process, &startup, &cell, now);
    assert_eq!(
        captured["readback_v1"]["runtime"]["version"]["revision"],
        "1"
    );
    assert_eq!(outbound(&captured)["value"], true);
    assert_eq!(outbound(&captured)["decision"], "allowed");
    assert_eq!(
        updated["readback_v1"]["runtime"]["version"]["revision"],
        "2"
    );
    assert_eq!(outbound(&updated)["value"], false);
    assert_eq!(outbound(&updated)["decision"], "denied");
    for key in ["process_instance", "startup_snapshot_id", "startup"] {
        assert_eq!(captured["readback_v1"][key], updated["readback_v1"][key]);
    }
    assert_ne!(
        captured["readback_v1"]["runtime"]["effective_digest"],
        updated["readback_v1"]["runtime"]["effective_digest"]
    );
}

#[test]
fn fallback_and_expired_observations_distinguish_hold_last_values_from_admission() {
    let now = Instant::now();
    let process = ReadbackProcess::new(Scope::EventGateway, now);
    let startup = snapshot();
    let cell = SnapshotCell::platform(Scope::EventGateway);
    let cold = readback(&process, &startup, &cell, now);
    assert_eq!(cold["readback_v1"]["runtime"]["freshness"], "cold_fallback");
    assert_eq!(cold["readback_v1"]["runtime"]["version"], Value::Null);
    assert_eq!(outbound(&cold)["value"], true);
    assert_eq!(outbound(&cold)["decision"], "denied");
    cell.install(
        platform_version(Uuid::new_v4(), 1, true),
        now,
        Duration::ZERO,
    )
    .unwrap();
    let fresh = readback(&process, &startup, &cell, now + Duration::from_secs(30));
    let stale = readback(
        &process,
        &startup,
        &cell,
        now + Duration::from_millis(30_001),
    );
    assert_eq!(fresh["readback_v1"]["runtime"]["freshness"], "fresh");
    assert_eq!(outbound(&fresh)["decision"], "allowed");
    assert_eq!(stale["readback_v1"]["runtime"]["freshness"], "stale");
    assert_eq!(stale["readback_v1"]["runtime"]["source_age_ms"], 30_001);
    assert_eq!(outbound(&stale)["value"], true);
    assert_eq!(outbound(&stale)["decision"], "denied");
    assert_eq!(
        fresh["readback_v1"]["startup"],
        stale["readback_v1"]["startup"]
    );
}

#[test]
fn combined_encoding_enforces_a_total_bound() {
    let startup = br#"{"schema_version":1}"#;
    let bytes =
        encode_extension(startup, &json!({"catalog_version": 1}), MAX_READBACK_BYTES).unwrap();
    assert_eq!(
        encode_extension(startup, &json!({"catalog_version": 1}), bytes.len() - 1),
        Err(EncodeError::SnapshotTooLarge)
    );
    assert_eq!(
        encode_extension(startup, &json!({"catalog_version": 1}), bytes.len()),
        Ok(bytes)
    );
}
