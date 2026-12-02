use super::*;
use crate::sandbox::ownership_retry_hint::OwnershipRetryHints;
use layer2_core::agent_ownership::{Member, OwnershipCoordinator, PROTOCOL_VERSION};
use mongodb::{
    event::{command::CommandEvent, EventHandler},
    options::ClientOptions,
};
use std::sync::atomic::{AtomicUsize, Ordering};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn bootstrap_workspace_wait_skips_all_retry_hint_reads() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable local Mongo required");
    assert!(uri.starts_with("mongodb://127.0.0.1:") || uri.starts_with("mongodb://localhost:"));
    let name = format!("cma_bootstrap_hint_{}", uuid::Uuid::new_v4().simple());
    let reads = Arc::new(AtomicUsize::new(0));
    let mut options = ClientOptions::parse(uri).await.unwrap();
    let database = name.clone();
    let observed = reads.clone();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            if event.db == database && matches!(event.command_name.as_str(), "find" | "aggregate") {
                observed.fetch_add(1, Ordering::SeqCst);
            }
        }
    }));
    let client = mongodb::Client::with_options(options).unwrap();
    let store = Arc::new(
        crate::store::MongoSandboxStore::open(&client, &name)
            .await
            .unwrap()
            .enable_agent_ownership("manager".into())
            .await
            .unwrap()
            .with_ownership_retry_hints(true),
    );
    let manager = OwnershipCoordinator::register(
        store.agent_ownership.as_ref().unwrap().clone(),
        Member {
            instance_id: "manager".into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://fixture.invalid".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 8,
        },
    )
    .await
    .unwrap();
    store.install_sandbox_admission_routing_fixture().unwrap();
    let fixture = BootstrapHarness::with_store(store.clone(), None).await;
    let agent = fixture.admit(None).await;
    let authority = manager.acquire(&agent.id).await.unwrap().unwrap();
    let now = SystemTime::now();
    let claimed = authority
        .run(store.claim_agent_work(
            &agent.id,
            "bootstrap-worker",
            rfc3339_at(now),
            rfc3339_at(now + Duration::from_secs(30)),
        ))
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(claimed.status, AgentStatus::Starting);
    assert!(claimed.has_no_runtime_effects());
    assert!(claimed.work.lease.is_some());
    assert!(store.ownership_retry_hints().is_some());
    let before = reads.load(Ordering::SeqCst);
    assert!(before > 0, "the monitor observed the fixture's claim");
    assert!(store.capture(&claimed, &authority.token).await.is_none());
    assert_eq!(reads.load(Ordering::SeqCst), before);
    client.database(&name).drop().await.unwrap();
}
