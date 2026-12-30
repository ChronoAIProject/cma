use super::{
    fake_nyxid::FakeNyxid,
    fake_provider::{FakeProvider, FakeProviderConfig},
    runner_process::{binary, database::DatabaseFixture},
    support::{Envelope, Fixture},
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use mongodb::bson::{doc, Document};
use serde_json::json;
use std::{net::SocketAddr, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::Command,
};

#[allow(dead_code)]
#[path = "../fake_cma.rs"]
mod fake_cma;

#[path = "../support/child_listener.rs"]
mod child_listener;

struct Startup {
    fixture: Fixture,
    provider: FakeProvider,
    nyxid: FakeNyxid,
}
impl Startup {
    async fn new() -> Self {
        Self {
            fixture: Fixture::new(|_| {}, Default::default()).await,
            provider: FakeProvider::start_routed(FakeProviderConfig::default()).await,
            nyxid: FakeNyxid::start().await,
        }
    }
    fn command(&self, listen: SocketAddr) -> Command {
        let mut command = Command::new(binary());
        command.env_clear().kill_on_drop(true)
            .env("RUST_MIN_STACK", "33554432")
            .env("RUST_LOG", "cmaeg=info")
            .env("CMAEG_LISTEN", listen.to_string())
            .env("CMAEG_METRICS_LISTEN", "127.0.0.1:0")
            .env("CMAEG_PUBLIC_URL", format!("http://{listen}"))
            .env("CMAEG_CMA_BASE_URL", &self.fixture.record_origin)
            .env("CMAEG_NYXID_BASE_URL", &self.nyxid.base_url)
            .env("CMAEG_CMA_SERVICE_TOKEN", "startup-service-sentinel")
            .env("CMAEG_MASTER_KEYS", format!("1:{}", STANDARD.encode([1; 32])))
            .env("CMAEG_REPLICAS_ENABLED", "true")
            .env("CMAEG_PROVIDERS", json!([{
                "slug":"cma_codex","base_url":self.provider.base_url(),"kind":"responses_http","max_inflight":1,
                "paths":{"agent_card":"/.well-known/agent-card.json","binding":"/api/v1/cmaeg/bindings/{binding_id}",
                    "conversation":"/api/v1/cmaeg/bindings/{binding_id}/conversations/{conversation_id}",
                    "responses":"/api/v2/responses","recovery":{"response":"/api/v2/responses/{response_id}","events":"/api/v2/responses/{response_id}/events"}}
            }]).to_string());
        command
    }
    async fn rejected(&self, mut command: Command, diagnostic: &str) {
        let output = tokio::time::timeout(Duration::from_secs(10), command.output())
            .await
            .expect("startup rejection must be bounded")
            .unwrap();
        assert!(!output.status.success());
        let logs = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            logs.contains(diagnostic),
            "missing safe startup diagnostic {diagnostic}"
        );
        for forbidden in [
            "CMAEG_BOUND_LISTENERS",
            "CMAEG listening",
            "provider accepted turn",
            "startup-service-sentinel",
        ] {
            assert!(!logs.contains(forbidden), "unexpected startup output");
        }
        assert!(self
            .provider
            .requests()
            .iter()
            .all(|r| r.method != "POST" && r.method != "PUT"));
    }
}

#[tokio::test]
async fn startup_without_replica_mode_serves_durable_ingress() {
    for mode in [None, Some("false")] {
        assert_non_replica_startup(mode).await;
    }
}

#[tokio::test]
async fn startup_without_replica_mode_in_kubernetes_refuses_wildcard_listener() {
    let f = Startup::new().await;
    let mut command = f.command("0.0.0.0:8090".parse().unwrap());
    command
        .env("CMAEG_PUBLIC_URL", "http://127.0.0.1:8090")
        .env("CMAEG_REPLICAS_ENABLED", "false")
        .env("KUBERNETES_SERVICE_HOST", "kubernetes.example");
    f.rejected(command, "CMAEG_REPLICAS_ENABLED=true is required")
        .await;
}

async fn assert_non_replica_startup(mode: Option<&str>) {
    let mut f = Startup::new().await;
    let records = fake_cma::FakeCma::start(false).await;
    let channel = f
        .fixture
        .state
        .resolver
        .resolve(f.fixture.id.as_str())
        .await
        .unwrap();
    let keys = &f.fixture.state.master_keys;
    let mut definition = channel.definition.clone();
    definition.secrets.provider_credential =
        Some(cmaeg_core::channel::Secret::new("provider-startup-fixture"));
    definition.reply.ack_after_ms = 0;
    definition.reply.auto_final = false;
    let blob = cmaeg_core::seal::seal_blob(keys, definition.to_blob_json().to_string().as_bytes())
        .unwrap();
    records.seed(
        definition.record_id.as_str(),
        &definition.owner.subject,
        blob,
    );
    let pointer = cmaeg_core::seal::ChannelPointer {
        v: 1,
        record_id: definition.record_id.clone(),
        record_url: format!(
            "{}/api/v1/gateway/channel-records/{}",
            records.base_url, definition.record_id
        ),
    };
    f.fixture.id = pointer.seal_id(keys).unwrap();
    let mut command = f.command("127.0.0.1:0".parse().unwrap());
    command
        .env_remove("CMAEG_REPLICAS_ENABLED")
        .env("CMAEG_CMA_BASE_URL", &records.base_url)
        .env("CMAEG_CMA_SERVICE_TOKEN", "cma-service")
        .env("CMAEG_DRAIN_SECONDS", "5");
    if let Some(value) = mode {
        command.env("CMAEG_REPLICAS_ENABLED", value);
    }
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap()).lines();
    let listen: SocketAddr = tokio::time::timeout(Duration::from_secs(15), async {
        while let Some(line) = stdout.next_line().await.unwrap() {
            if let Some(addresses) = line.strip_prefix("CMAEG_BOUND_LISTENERS ") {
                return addresses
                    .split_whitespace()
                    .next()
                    .unwrap()
                    .parse()
                    .unwrap();
            }
        }
        panic!("gateway exited before reporting its listener")
    })
    .await
    .unwrap();
    let logs = tokio::spawn(async move { while stdout.next_line().await.unwrap().is_some() {} });
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            assert!(
                child.try_wait().unwrap().is_none(),
                "gateway exited before readiness"
            );
            if let Ok(ready) = f
                .fixture
                .client
                .get(format!("http://{listen}/readyz"))
                .send()
                .await
            {
                if ready.status() == 200 {
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    f.fixture.url = format!("http://{listen}/v1/callbacks/{}", f.fixture.id);
    let envelope = Envelope::new();
    let response = f.fixture.send(&envelope).await;
    assert_eq!(response.status(), 202);
    assert_eq!(
        response.json::<serde_json::Value>().await.unwrap()["status"],
        "accepted"
    );
    f.provider.wait_for_posts(1).await;
    records
        .routed_phase(&f.fixture.state.master_keys, "completed")
        .await;
    assert_eq!(f.fixture.send(&envelope).await.status(), 202);
    assert_eq!(
        f.provider
            .requests()
            .iter()
            .filter(|request| request.method == "POST")
            .count(),
        1
    );
    child.kill().await.unwrap();
    child.wait().await.unwrap();
    logs.await.unwrap();
}

#[tokio::test]
async fn startup_rejects_missing_direct_database() {
    let f = Startup::new().await;
    let command = f.command("127.0.0.1:0".parse().unwrap());
    f.rejected(command, "replica mode requires direct Mongo")
        .await;
}

#[tokio::test]
#[ignore = "requires authenticated disposable service Mongo fixture"]
async fn startup_rejects_unmigrated_replica_indexes() {
    let f = Startup::new().await;
    let database = DatabaseFixture::new(binary()).await;
    let mut command = f.command("127.0.0.1:0".parse().unwrap());
    database.configure_gateway(&mut command);
    f.rejected(command, "index").await;
    database
        .admin
        .database(&database.name)
        .drop()
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires authenticated disposable service Mongo fixture"]
async fn startup_loopback_membership_matches_fixed_and_ephemeral_listeners() {
    for ip in ["127.0.0.1", "::1"] {
        for ephemeral in [false, true] {
            assert_membership(ip, ephemeral, false).await;
        }
    }
    assert_membership("127.0.0.1", false, true).await;
}

async fn assert_membership(ip: &str, ephemeral: bool, explicit: bool) {
    let f = Startup::new().await;
    let database = DatabaseFixture::replicas(binary()).await;
    let ip = ip.parse().unwrap();
    let reservation = (!ephemeral).then(|| child_listener::ChildListener::reserve(ip));
    let mut listen = reservation.as_ref().map_or(SocketAddr::new(ip, 0), |port| port.address);
    let mut command = f.command(listen);
    database.configure_gateway(&mut command);
    let advertised = if explicit {
        format!("http://127.0.0.2:{}", listen.port())
    } else {
        format!("http://{listen}")
    };
    if explicit {
        command.env("CMAEG_REPLICA_ADDRESS", &advertised);
    }
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap()).lines();
    if ephemeral {
        listen = tokio::time::timeout(Duration::from_secs(15), async {
            while let Some(line) = stdout.next_line().await.unwrap() {
                if let Some(addresses) = line.strip_prefix("CMAEG_BOUND_LISTENERS ") {
                    return addresses
                        .split_whitespace()
                        .next()
                        .unwrap()
                        .parse()
                        .unwrap();
                }
            }
            panic!("child exited before listener announcement")
        })
        .await
        .unwrap();
    }
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            assert!(
                child.try_wait().unwrap().is_none(),
                "gateway exited before readiness"
            );
            if let Ok(response) = client.get(format!("http://{listen}/readyz")).send().await {
                if response.status().is_success() {
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    let member = database
        .admin
        .database(&database.name)
        .collection::<Document>(cmaeg::records::mongo::INTERACTIONS)
        .find_one(doc! {"replica.kind":"member"})
        .await
        .unwrap()
        .unwrap();
    let keys =
        cmaeg_core::seal::MasterKeyRing::parse(&format!("1:{}", STANDARD.encode([1; 32]))).unwrap();
    let opened = cmaeg_core::seal::open_interaction(
        &keys,
        member.get_str("_id").unwrap(),
        member.get_binary_generic("blob").unwrap(),
    )
    .unwrap();
    let member: serde_json::Value = serde_json::from_slice(&opened.payload).unwrap();
    assert_eq!(
        member["origin"],
        if explicit {
            advertised
        } else {
            format!("http://{listen}")
        }
    );
    assert_ne!(listen.port(), 0);
    child.kill().await.unwrap();
    child.wait().await.unwrap();
    database
        .admin
        .database(&database.name)
        .drop()
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires authenticated disposable service Mongo fixture"]
async fn startup_rejects_missing_non_loopback_address_and_mismatched_port() {
    let f = Startup::new().await;
    let database = DatabaseFixture::replicas(binary()).await;
    let mut command = f.command("0.0.0.0:18999".parse().unwrap());
    database.configure_gateway(&mut command);
    f.rejected(command, "CMAEG_REPLICA_ADDRESS is required")
        .await;
    let mut command = f.command("127.0.0.1:18999".parse().unwrap());
    database.configure_gateway(&mut command);
    command.env("CMAEG_REPLICA_ADDRESS", "http://127.0.0.1:18998");
    f.rejected(
        command,
        "replica advertised port must match gateway listener",
    )
    .await;
    database
        .admin
        .database(&database.name)
        .drop()
        .await
        .unwrap();
}
