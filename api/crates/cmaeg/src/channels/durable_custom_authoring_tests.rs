use super::{
    creation,
    management::{self, ManagementError, ManagementState},
    mutation_fixture::{owner, Fixture},
    ChannelCreateRequest,
};
use crate::{
    delivery::{custom::CustomDelivery, router::ShardedScheduler},
    http::relay_capabilities,
    providers::{ProviderClient, ProviderRegistry},
    records::RecordError,
    serve_routed,
    turns::TurnTracker,
    Config,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::json;
use std::{process::Command, sync::atomic::Ordering, sync::Arc};

const PROBE: &str = "CMAEG_TEST_DURABLE_CUSTOM_AUTHORING";

#[test]
fn durable_custom_authoring_with_http_records() {
    run_probe("http");
}

#[test]
#[ignore = "requires an authenticated disposable Mongo replica set"]
fn durable_custom_authoring_with_mongo_records() {
    run_probe("mongo");
}

fn run_probe(backend: &str) {
    // Startup reads process configuration. Isolate the fixture from the host
    // environment and other tests that load startup configuration.
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "--ignored",
            "--exact",
            "channels::durable_custom_authoring_tests::durable_custom_authoring_probe",
            "--nocapture",
        ])
        .env_clear()
        .env(PROBE, backend)
        .env("CMAEG_PUBLIC_URL", "https://gateway.example")
        .env("CMAEG_CMA_BASE_URL", "https://manager.example")
        .env("CMAEG_NYXID_BASE_URL", "https://identity.example")
        .env(
            "CMAEG_MASTER_KEYS",
            format!("1:{}", STANDARD.encode([74; 32])),
        )
        .env("CMAEG_CMA_SERVICE_TOKEN", "fixture-service");
    for name in ["CMA_AUTHENTICATED_TEST_MONGODB_URI", "LLVM_PROFILE_FILE"] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    let result = command.output().unwrap();
    let stdout = String::from_utf8_lossy(&result.stdout);
    assert!(
        result.status.success() && stdout.contains("1 passed"),
        "{stdout}\n{}",
        String::from_utf8_lossy(&result.stderr)
    );
}

#[tokio::test]
#[ignore = "runs in the isolated configuration probe subprocess"]
async fn durable_custom_authoring_probe() {
    let mongo = match std::env::var(PROBE).as_deref() {
        Ok("mongo") => true,
        Ok("http") => false,
        Err(std::env::VarError::NotPresent) => return,
        _ => panic!("unexpected fixture backend"),
    };
    let fixture = Fixture::new(mongo, false).await;
    let creator = owner("alice", false);
    let state = compose(&fixture, true).await;
    assert_eq!(state.records.database().is_some(), mongo);
    assert_capabilities(&state, true, &["cma_codex"]);

    let created = management::create(&state, &creator, request(&fixture, "cma_codex"))
        .await
        .unwrap();
    let retained = creation::load_record(&state, &creator, &created.record_id)
        .await
        .unwrap();
    assert!(retained.definition.durable_custom_execution);
    assert_eq!(retained.record.version, created.version);

    let unsupported = management::create(&state, &creator, request(&fixture, "legacy")).await;
    assert!(
        matches!(&unsupported, Err(ManagementError::Invalid(error))
            if error.message == "durable Custom execution requires providers configured for response recovery"),
        "{unsupported:?}"
    );
    assert_eq!(*fixture.peer.calls.lock().unwrap(), ["PUT"]);
    if !mongo {
        fixture
            .peer
            .refuse_record_writes
            .store(true, Ordering::SeqCst);
        let unavailable =
            management::create(&state, &creator, request(&fixture, "cma_codex")).await;
        assert!(
            matches!(
                &unavailable,
                Err(ManagementError::Record(RecordError::Unavailable(_)))
            ),
            "{unavailable:?}"
        );
        assert_eq!(*fixture.peer.calls.lock().unwrap(), ["PUT"]);
    }

    let no_replay = compose(&fixture, false).await;
    assert_capabilities(&no_replay, false, &[]);
    let disabled = management::create(&no_replay, &creator, request(&fixture, "cma_codex")).await;
    assert!(matches!(
        disabled,
        Err(ManagementError::Invalid(error)) if error.message == "custom_durable_execution_disabled"
    ));
    assert_eq!(*fixture.peer.calls.lock().unwrap(), ["PUT"]);
    fixture.cleanup().await;
}

async fn compose(fixture: &Fixture, replay: bool) -> ManagementState {
    let mut provider = json!({
        "slug":"cma_codex", "base_url":fixture.base, "kind":"responses_http",
        "paths":{
            "agent_card":"/card",
            "binding":"/bindings/{binding_id}",
            "conversation":"/bindings/{binding_id}/conversations/{conversation_id}",
            "responses":"/responses"
        },
        "max_inflight":8
    });
    let mut legacy = provider.clone();
    legacy["slug"] = "legacy".into();
    if replay {
        provider["paths"]["recovery"] = json!({
            "response":"/responses/{response_id}",
            "events":"/responses/{response_id}/events"
        });
    }
    let mut config = Config::from_env().unwrap();
    config.providers = ProviderRegistry::parse(&json!([provider, legacy]).to_string()).unwrap();
    let mut state = fixture.state().await;
    state.providers = Arc::new(ProviderClient::from_config(&config).unwrap());
    let (delivery, _receiver) = ShardedScheduler::channel(1);
    serve_routed::compose(
        &config,
        &mut state,
        serve_routed::Deps {
            media: None,
            tool_providers: Arc::default(),
            delivery: Arc::new(delivery),
            tracker: TurnTracker::new(crate::http::readiness::Readiness::initialized()),
            custom: CustomDelivery::new(fixture.base.clone(), Arc::default()),
            partitions: None,
        },
    )
    .await
    .unwrap();
    state
}

fn assert_capabilities(state: &ManagementState, enabled: bool, providers: &[&str]) {
    let authoring = relay_capabilities::view(state);
    assert_eq!(authoring.custom_durable_execution_enabled, Some(enabled));
    assert_eq!(authoring.response_recovery_providers.unwrap(), providers);
}

fn request(fixture: &Fixture, provider: &str) -> ChannelCreateRequest {
    let mut body = fixture.body();
    body["provider"]["slug"] = provider.into();
    body["profile"]["metadata"]["provider"] = provider.into();
    body["sources"] = json!([{
        "type":"custom",
        "auth":{"type":"nyxid_key","key_hashes":[format!("sha256:{}", "a".repeat(64))]}
    }]);
    body["partition"]["key"] = "fixed".into();
    body["durable_custom_execution"] = true.into();
    serde_json::from_value(body).unwrap()
}
