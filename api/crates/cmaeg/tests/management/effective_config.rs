use super::binary_support::{EphemeralGateway, MountedSecrets};
use super::*;

pub(super) const PATH: &str = "/v1/admin/effective-config";
const PREFIX: &str =
    r#"{"event":"effective_config","level":"INFO","target":"cma_effective_config","payload":"#;
const CANARY: &str = "fixture-private-setting-canary";
const RUNTIME_SWITCH_SOURCE: &str = "CMAEG_RUNTIME_SWITCH_SOURCE";
const READBACK_GATE: &str = "CMAEG_EFFECTIVE_CONFIG_READBACK_ENABLED";
const AUTHORITY_BACKOFF: &str = "CMAEG_NATIVE_DISCORD_AUTHORITY_REFUSED_BACKOFF_ENABLED";

#[tokio::test]
async fn route_requires_exact_verified_settings_grant_for_get_and_head() {
    let provider = FakeProvider::start(FakeProviderConfig::default()).await;
    let cma = FakeCma::start(false).await;
    let nyxid = FakeNyxid::start().await;
    let mut state = management_state(&provider, &cma, &nyxid, key_ring(1));
    let auth = cma_service_auth::NyxIdAuth::new(
        &nyxid.base_url,
        cma_service_auth::Service::EventGateway,
        "gateway-management",
        "gateway-management-fixture".into(),
    )
    .unwrap();
    state.creator_auth = Arc::new(
        CreatorAuthenticator::new(&nyxid.base_url)
            .unwrap()
            .with_service(auth),
    );
    let (base, stop, task) = serve_app(state).await;
    let client = Client::new();
    let url = format!("{base}{PATH}");
    for (token, status) in [
        (None, 401),
        (Some("fixture-settings-foreign"), 401),
        (Some("fixture-settings-expired"), 401),
        (Some("fixture-settings-revoked"), 401),
        (Some("token-alice"), 403),
        (Some("token-alice-manager"), 403),
        (Some("fixture-settings-admin"), 403),
        (Some("fixture-settings-wildcard"), 403),
        (Some("nyx_fixture"), 403),
        (Some("fixture-settings"), 503), // Verified, but this router has no startup snapshot.
    ] {
        for method in [reqwest::Method::GET, reqwest::Method::HEAD] {
            let mut request = client.request(method.clone(), &url);
            if let Some(token) = token {
                request = request.bearer_auth(token);
            }
            let response = request.send().await.unwrap();
            assert_eq!(response.status(), status, "{method} {token:?}");
            assert_eq!(response.headers()["cache-control"], "no-store");
            if method == reqwest::Method::HEAD {
                assert!(response.bytes().await.unwrap().is_empty());
            } else if status == 503 {
                assert_eq!(
                    response.json::<serde_json::Value>().await.unwrap()["detail"],
                    "effective_config_unavailable"
                );
            }
        }
    }
    assert_eq!(client.post(&url).send().await.unwrap().status(), 405);
    nyxid.close().await;
    for method in [reqwest::Method::GET, reqwest::Method::HEAD] {
        let response = client
            .request(method.clone(), &url)
            .bearer_auth("fixture-uncached-settings")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 503);
        assert_eq!(response.headers()["cache-control"], "no-store");
        if method == reqwest::Method::HEAD {
            assert!(response.bytes().await.unwrap().is_empty());
        } else {
            assert_eq!(
                response.json::<serde_json::Value>().await.unwrap()["detail"],
                "NyxID authentication is temporarily unavailable."
            );
        }
    }
    stop.send(()).unwrap();
    task.await.unwrap();
    cma.close().await;
    provider.close().await;
}

#[tokio::test]
async fn boot_snapshot_has_complete_coverage_and_redacts_credentials_with_trace_on_or_off() {
    let provider = FakeProvider::start(FakeProviderConfig::default()).await;
    let cma = FakeCma::start(false).await;
    let nyxid = FakeNyxid::start().await;
    let files = MountedSecrets::new();
    for (trace_on, readback) in [
        ("true", None),
        ("false", Some("false")),
        ("false", Some("true")),
    ] {
        let mut command = files.command("127.0.0.1:0", &cma, &nyxid, &provider);
        command
            .env("RUST_LOG", "off")
            .env("CMAEG_NYXID_TURN_TRACE_ENABLED", trace_on)
            .env("CMAEG_ROUTED_RECOVERY_ENABLED", "false")
            .env("CMAEG_STT_API_KEY", CANARY)
            .env_remove("CMAEG_STT_URL")
            .env("CMAEG_ACK_TEXT", CANARY);
        if let Some(value) = readback {
            command.env(READBACK_GATE, value);
        } else {
            command.env_remove(READBACK_GATE);
        }
        let explicit_backoff = trace_on == "true";
        if explicit_backoff {
            command
                .env(AUTHORITY_BACKOFF, "true")
                .env(RUNTIME_SWITCH_SOURCE, "environment");
        } else {
            command
                .env_remove(AUTHORITY_BACKOFF)
                .env_remove(RUNTIME_SWITCH_SOURCE);
        }
        let log_path = files
            .dir
            .join(format!("effective-{trace_on}-{readback:?}.log"));
        let gateway = EphemeralGateway::start(command, &log_path).await;
        let port = reqwest::Url::parse(&gateway.base).unwrap().port().unwrap();
        let body = tokio::time::timeout(std::time::Duration::from_secs(3), async {
            loop {
                let output = std::fs::read_to_string(&log_path).unwrap();
                if let Some(body) = output.lines().find_map(payload) {
                    return body.to_owned();
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("one complete snapshot line");
        gateway.shutdown().await;
        let output = std::fs::read_to_string(&log_path).unwrap();
        assert_eq!(output.lines().filter_map(payload).count(), 1);
        assert!(body.len() > 2 * 1024);
        assert!(!output.contains(CANARY));
        let snapshot: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(snapshot["coverage"]["errors"], json!([]));
        assert_eq!(snapshot["hash_complete"], true);
        let row = |group: &str, name: &str| {
            snapshot[group]
                .as_array()
                .unwrap()
                .iter()
                .find(|setting| setting["name"] == name)
                .unwrap_or_else(|| panic!("missing {name}"))
        };
        assert_eq!(
            row("effects", "http_listener_port")["value"],
            port.to_string()
        );
        assert_eq!(
            row("settings", "CMAEG_STT_API_KEY")["state"],
            "not_applicable"
        );
        assert_eq!(row("settings", "CMAEG_STT_API_KEY")["value"], "[REDACTED]");
        assert_eq!(row("settings", "CMAEG_MASTER_KEYS")["via"], "secret_file");
        assert_eq!(
            row("settings", "CMAEG_NATIVE_DISCORD_ENABLED")["source"],
            "default"
        );
        assert_eq!(
            row("settings", "CMAEG_NATIVE_DISCORD_ENABLED")["value"],
            false
        );
        let source = if trace_on == "true" { "env" } else { "default" };
        let runtime_switch_source = row("settings", RUNTIME_SWITCH_SOURCE);
        assert_eq!(runtime_switch_source["value"], "environment");
        assert_eq!(runtime_switch_source["source"], source);
        let gate = row("settings", READBACK_GATE);
        assert_eq!(gate["value"], readback == Some("true"));
        assert_eq!(
            gate["source"],
            if readback.is_some() { "env" } else { "default" }
        );
        let backoff = row("settings", AUTHORITY_BACKOFF);
        assert_eq!(backoff["value"], explicit_backoff);
        assert_eq!(backoff["source"], source);
    }
    nyxid.close().await;
    cma.close().await;
    provider.close().await;
}

pub(super) fn payload(line: &str) -> Option<&str> {
    line.strip_prefix(PREFIX)?.strip_suffix('}')
}

#[tokio::test]
async fn authorized_readback_observes_the_same_policy_cell_after_install() {
    use cma_effective_config::{
        readback::ReadbackProcess, Mode, Recorder, Registry, Service, StartupMetadata,
    };
    use cma_runtime_policy::{
        OperationPolicy, RegistryV1, Revision, RuntimePolicyReader, Scope, SnapshotCell,
        SnapshotVersion, ValidatedSnapshot,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    struct Counted {
        cell: SnapshotCell,
        reads: AtomicUsize,
    }
    impl RuntimePolicyReader for Counted {
        fn for_operation(&self, now: Instant) -> OperationPolicy {
            self.reads.fetch_add(1, Ordering::SeqCst);
            self.cell.for_operation(now)
        }
    }

    let scope = Scope::EventGateway;
    let policy = Arc::new(Counted {
        cell: SnapshotCell::platform(scope),
        reads: AtomicUsize::new(0),
    });
    let startup = Recorder::new(Registry::new(Service::EventGateway, &[]), Mode::Execution)
        .freeze(StartupMetadata::current("").unwrap())
        .unwrap();
    let startup_bytes = startup.bytes().to_vec();
    let provider = FakeProvider::start(FakeProviderConfig::default()).await;
    let cma = FakeCma::start(false).await;
    let nyxid = FakeNyxid::start().await;
    let mut state = management_state(&provider, &cma, &nyxid, key_ring(1));
    let auth = cma_service_auth::NyxIdAuth::new(
        &nyxid.base_url,
        cma_service_auth::Service::EventGateway,
        "gateway-management",
        "gateway-management-fixture".into(),
    )
    .unwrap();
    state.creator_auth = Arc::new(
        CreatorAuthenticator::new(&nyxid.base_url)
            .unwrap()
            .with_service(auth),
    );
    state.providers = Arc::new(
        ProviderClient::new(
            registry(provider.base_url()),
            Duration::from_secs(1),
            Duration::from_secs(2),
            8,
        )
        .unwrap()
        .with_runtime_policy(policy.clone()),
    );
    let snapshot = Arc::new(cma_effective_config::StartupSnapshotCell::new());
    snapshot.install(startup).expect("install startup snapshot");
    let state =
        state.with_effective_config(snapshot, Some(ReadbackProcess::new(scope, Instant::now())));
    let (base, stop, task) = serve_app(state).await;
    let client = Client::new();
    let url = format!("{base}{PATH}");
    for (token, status) in [
        (None, 401),
        (Some("token-alice"), 403),
        (Some("fixture-settings-wildcard"), 403),
    ] {
        let req = client.get(&url);
        let response = match token {
            Some(token) => req.bearer_auth(token),
            None => req,
        }
        .send()
        .await
        .unwrap();
        assert_eq!(response.status(), status);
        assert_eq!(response.headers()["cache-control"], "no-store");
    }
    assert_eq!(policy.reads.load(Ordering::SeqCst), 0);
    let document: serde_json::Value = serde_json::from_str(&cmaeg::openapi::snapshot()).unwrap();
    let schema = &document["paths"]["/admin/effective-config"]["get"]["responses"]["200"]
        ["content"]["application/json"]["schema"];
    let validator = jsonschema::options()
        .with_draft(jsonschema::Draft::Draft202012)
        .should_validate_formats(true)
        .build(schema)
        .unwrap();
    validator
        .validate(&serde_json::from_slice(&startup_bytes).unwrap())
        .unwrap();
    let epoch = uuid::Uuid::new_v4();
    for (revision, age, freshness, decision) in [
        (None, Duration::ZERO, "cold_fallback", "denied"),
        (Some(1), Duration::ZERO, "fresh", "allowed"),
        (Some(2), Duration::from_secs(31), "stale", "denied"),
    ] {
        if let Some(revision) = revision {
            policy
                .cell
                .install(
                    ValidatedSnapshot::from_effective(
                        SnapshotVersion::v1(epoch, Revision::new(revision).unwrap()),
                        scope,
                        RegistryV1::defaults(scope),
                    )
                    .unwrap(),
                    Instant::now(),
                    age,
                )
                .unwrap();
        }
        let before = policy.reads.load(Ordering::SeqCst);
        let response = client
            .get(&url)
            .bearer_auth("fixture-settings")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(response.headers()["cache-control"], "no-store");
        let mut body: serde_json::Value = response.json().await.unwrap();
        validator.validate(&body).unwrap();
        if revision == Some(1) {
            for (path, value) in [
                ("/runtime/values/0/value", json!("true")),
                ("/runtime/values/0/source", json!("unknown")),
                ("/runtime/values/0/decision", json!("unknown")),
                ("/runtime", json!({})),
                (
                    "/deployment",
                    json!({"generation": 42, "binding": "verified"}),
                ),
                ("/deployment/binding", json!("verified")),
                ("/runtime/version/revision", json!(1)),
                ("/runtime/version/revision", json!("01")),
                ("/runtime/source_age_ms", json!(-1)),
                ("/process_uptime_ms", json!(-1)),
                ("/observed_at", json!("invalid")),
                ("/process_instance", json!("invalid")),
                ("/catalog_digest", json!("invalid")),
            ] {
                let mut invalid = body.clone();
                *invalid["readback_v1"].pointer_mut(path).unwrap() = value;
                assert!(
                    !validator.is_valid(&invalid),
                    "invalid readback accepted at {path}"
                );
            }
        }
        let runtime = &body["readback_v1"]["runtime"];
        assert_eq!(runtime["freshness"], freshness);
        let outbound = runtime["values"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["key"] == "CMAEG_OUTBOUND_MESSAGES_WRITES_ENABLED")
            .unwrap();
        assert_eq!(outbound["value"], true);
        assert_eq!(outbound["decision"], decision);
        if let Some(revision) = revision {
            assert_eq!(runtime["version"]["revision"], revision.to_string());
        } else {
            assert!(runtime["version"].is_null());
        }
        assert_eq!(policy.reads.load(Ordering::SeqCst), before + 1);
        body.as_object_mut().unwrap().remove("readback_v1").unwrap();
        assert_eq!(
            body,
            serde_json::from_slice::<serde_json::Value>(&startup_bytes).unwrap()
        );
    }
    let head = client
        .head(&url)
        .bearer_auth("fixture-settings")
        .send()
        .await
        .unwrap();
    assert_eq!(head.status(), 200);
    assert_eq!(head.headers()["cache-control"], "no-store");
    assert!(head.bytes().await.unwrap().is_empty());
    stop.send(()).unwrap();
    task.await.unwrap();
    nyxid.close().await;
    cma.close().await;
    provider.close().await;
}
