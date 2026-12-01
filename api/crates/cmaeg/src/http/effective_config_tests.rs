use super::*;
use cma_effective_config::{
    readback::MAX_READBACK_BYTES, Mode, Origin, Protected, ReadPhase, Recorder, Registry, Scope,
    Service, Setting, StartupMetadata,
};
use cma_runtime_policy::{RegistryV1, Scope as PolicyScope, SnapshotCell};
use serde_json::Value;
use std::time::Instant;

static PRIVATE: Setting<Protected> =
    Setting::protected("FIXTURE_PRIVATE", Scope::Serve, ReadPhase::Startup);
const CANARY: &str = "fixture-private-readback-value";

fn startup(value: &str) -> SanitizedSnapshot {
    static SETTINGS: &[&cma_effective_config::Descriptor] = &[PRIVATE.descriptor()];
    let mut recorder = Recorder::new(
        Registry::new(Service::EventGateway, SETTINGS),
        Mode::Execution,
    );
    cma_effective_config::RegisteredLookup::new(|_: &str| value).read(&PRIVATE, &mut recorder);
    recorder.observe_secret(&PRIVATE, Origin::Env);
    recorder
        .freeze(StartupMetadata::current("").unwrap())
        .unwrap()
}

#[tokio::test]
async fn gate_off_returns_the_original_bytes_without_accessing_policy() {
    let startup = startup(CANARY);
    let result = response(
        &startup,
        None,
        || panic!("disabled readback read policy"),
        false,
    );
    assert_eq!(result.status(), StatusCode::OK);
    assert_eq!(result.headers()[header::CONTENT_TYPE], "application/json");
    assert_eq!(
        axum::body::to_bytes(result.into_body(), MAX_READBACK_BYTES)
            .await
            .unwrap(),
        startup.bytes()
    );
}

#[tokio::test]
async fn gate_on_adds_only_the_extension_and_head_is_empty() {
    let startup = startup(CANARY);
    let scope = PolicyScope::EventGateway;
    let readback = ReadbackProcess::new(scope, Instant::now());
    let cell = SnapshotCell::environment(scope, RegistryV1::defaults(scope)).unwrap();
    let result = response(&startup, Some(&readback), || Some(&cell), false);
    assert_eq!(result.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(result.into_body(), MAX_READBACK_BYTES)
        .await
        .unwrap();
    let mut extended: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        extended["readback_v1"]["runtime"]["values"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    assert_eq!(extended["settings"][0]["value"], "[REDACTED]");
    assert!(!String::from_utf8_lossy(&bytes).contains(CANARY));
    assert!(!String::from_utf8_lossy(&startup.event_line()).contains(CANARY));
    let other = self::startup("different-fixture-value");
    let other: Value = serde_json::from_slice(&readback.encode(&other, &cell).unwrap()).unwrap();
    assert_eq!(other["effective_hash"], extended["effective_hash"]);
    assert_eq!(
        other["readback_v1"]["catalog_digest"],
        extended["readback_v1"]["catalog_digest"]
    );
    assert_eq!(
        other["readback_v1"]["runtime"]["effective_digest"],
        extended["readback_v1"]["runtime"]["effective_digest"]
    );
    extended
        .as_object_mut()
        .unwrap()
        .remove("readback_v1")
        .unwrap();
    assert_eq!(
        extended,
        serde_json::from_slice::<Value>(startup.bytes()).unwrap()
    );

    let head = response(&startup, Some(&readback), || Some(&cell), true);
    assert_eq!(head.status(), StatusCode::OK);
    assert!(head.headers().contains_key(header::CONTENT_LENGTH));
    assert!(axum::body::to_bytes(head.into_body(), 0)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn unavailable_enabled_projection_fails_without_returning_startup_as_runtime() {
    let startup = startup(CANARY);
    let readback = ReadbackProcess::new(PolicyScope::EventGateway, Instant::now());
    let result = response(&startup, Some(&readback), || None, false);
    assert_eq!(result.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body: Value = serde_json::from_slice(
        &axum::body::to_bytes(result.into_body(), 4096)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(body["detail"], "effective_config_readback_unavailable");
}
