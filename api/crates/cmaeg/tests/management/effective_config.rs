use super::binary_support::{EphemeralGateway, MountedSecrets};
use super::*;
use std::{future::Future, time::Duration};
use tokio::time::{timeout, timeout_at, Instant};

pub(super) const PATH: &str = "/v1/admin/effective-config";
const PREFIX: &str =
    r#"{"event":"effective_config","level":"INFO","target":"cma_effective_config","payload":"#;
const CANARY: &str = "fixture-private-setting-canary";
const RUNTIME_SWITCH_SOURCE: &str = "CMAEG_RUNTIME_SWITCH_SOURCE";
const RETIRED_RECOVERY: &str = "CMAEG_ROUTED_RECOVERY_ENABLED";
const RETIRED_NATIVE_DISCORD: &[&str] = &[
    "CMAEG_NATIVE_DISCORD_ENABLED",
    "CMAEG_NATIVE_DISCORD_DISCOVERY_ENABLED",
    "CMAEG_NATIVE_DISCORD_FORWARDS_ENABLED",
    "CMAEG_NATIVE_DISCORD_RICH_CONTENT_ENABLED",
];
const AUTHORITY_BACKOFF: &str = "CMAEG_NATIVE_DISCORD_AUTHORITY_REFUSED_BACKOFF_ENABLED";

async fn readback_before<T>(
    deadline: Instant,
    stage: &str,
    request: impl Future<Output = reqwest::Result<T>>,
) -> Result<T, String> {
    timeout_at(deadline, request)
        .await
        .map_err(|_| {
            format!("snapshot HTTP readback exceeded the fixture deadline during {stage}")
        })?
        .map_err(|error| format!("snapshot HTTP readback failed during {stage}: {error}"))
}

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
            }
        }
    }
    assert_eq!(client.post(&url).send().await.unwrap().status(), 405);
    stop.send(()).unwrap();
    task.await.unwrap();
    nyxid.close().await;
    cma.close().await;
    provider.close().await;
}

#[tokio::test]
#[ignore = "requires authenticated disposable service Mongo fixture"]
async fn boot_snapshot_has_complete_coverage_and_redacts_credentials_with_trace_on_or_off() {
    let provider = FakeProvider::start(FakeProviderConfig::default()).await;
    let cma = FakeCma::start(false).await;
    let nyxid = FakeNyxid::start().await;
    let files = MountedSecrets::new();
    let client = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    for trace_on in ["true", "false"] {
        let mut command = files.command("127.0.0.1:0", &cma, &nyxid, &provider);
        let database = database::DatabaseFixture::replicas(std::path::Path::new(
            command.as_std().get_program(),
        ))
        .await;
        database.configure_gateway(&mut command);
        command
            .env("RUST_LOG", "off")
            .env("CMAEG_NYXID_TURN_TRACE_ENABLED", trace_on)
            .env(RETIRED_RECOVERY, "false")
            .envs(RETIRED_NATIVE_DISCORD.iter().map(|&key| (key, "true")))
            .env("CMAEG_STT_API_KEY", CANARY)
            .env_remove("CMAEG_STT_URL")
            .env("CMAEG_ACK_TEXT", CANARY);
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
        let log_path = files.dir.join(format!("effective-{trace_on}.log"));
        let gateway = EphemeralGateway::start(command, &log_path).await;
        let port = reqwest::Url::parse(&gateway.base).unwrap().port().unwrap();
        let readback_deadline = Instant::now() + Duration::from_secs(10);
        let endpoint = format!("{}{PATH}", gateway.base);
        let readback = async {
            let body = timeout(Duration::from_secs(3), async {
                loop {
                    let output = std::fs::read_to_string(&log_path)?;
                    if let Some(body) = output.lines().find_map(payload) {
                        return Ok::<_, std::io::Error>(body.to_owned());
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .map_err(|_| "expected one complete snapshot line".to_owned())?
            .map_err(|error| format!("could not read the snapshot line: {error}"))?;

            // All four operations share the deadline that started before the stdout wait.
            let get = readback_before(
                readback_deadline,
                "GET headers",
                client
                    .get(&endpoint)
                    .bearer_auth("fixture-settings")
                    .send(),
            )
            .await?;
            let (get_status, get_headers) = (get.status(), get.headers().clone());
            let get_body = readback_before(readback_deadline, "GET body", get.bytes()).await?;

            let head = readback_before(
                readback_deadline,
                "HEAD headers",
                client
                    .head(&endpoint)
                    .bearer_auth("fixture-settings")
                    .send(),
            )
            .await?;
            let (head_status, head_headers) = (head.status(), head.headers().clone());
            let head_body = readback_before(readback_deadline, "HEAD body", head.bytes()).await?;
            Ok::<_, String>((
                body,
                (get_status, get_headers, get_body),
                (head_status, head_headers, head_body),
            ))
        }
        .await;
        if let Err(diagnostic) = &readback {
            eprintln!("{diagnostic}");
        }
        gateway.shutdown().await;
        let cleanup = timeout(
            Duration::from_secs(10),
            database.admin.database(&database.name).drop(),
        )
        .await;
        let (body, (get_status, get_headers, get_body), (head_status, head_headers, head_body)) =
            readback.unwrap_or_else(|diagnostic| panic!("{diagnostic}"));
        cleanup
            .expect("disposable gateway database cleanup did not complete")
            .unwrap();
        assert_eq!(get_status, 200);
        assert_eq!(get_headers["cache-control"], "no-store");
        assert_eq!(get_headers["content-type"], "application/json");
        assert_eq!(get_body.as_ref(), body.as_bytes());
        assert_eq!(head_status, 200);
        assert_eq!(head_headers["cache-control"], "no-store");
        assert!(head_body.is_empty());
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
        for retired in std::iter::once(&RETIRED_RECOVERY).chain(RETIRED_NATIVE_DISCORD) {
            assert!(snapshot["settings"]
                .as_array()
                .unwrap()
                .iter()
                .all(|setting| setting["name"] != *retired));
        }
        let source = if trace_on == "true" { "env" } else { "default" };
        let runtime_switch_source = row("settings", RUNTIME_SWITCH_SOURCE);
        assert_eq!(runtime_switch_source["value"], "environment");
        assert_eq!(runtime_switch_source["source"], source);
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
