#[path = "support/direct_activity_contract.rs"]
mod direct_activity_contract;
#[allow(dead_code)]
#[path = "support/recording_admission.rs"]
mod recording_admission;
#[path = "support/recording_admission_contract.rs"]
mod recording_admission_contract;
#[path = "support/routed_harness.rs"]
mod routed_harness;

use base64::{engine::general_purpose::STANDARD, Engine as _};
use cmaeg::{
    channels::resolver::ResolvedChannel,
    delivery::{custom::CustomDelivery, router::ShardedScheduler},
    http::readiness::Readiness,
    ingress::routing_store::EventIdentity,
    providers::{ProviderClient, ProviderRegistry},
    records::RecordClient,
    turns::{
        routed::{Authority, ExecutionError},
        TurnTracker,
    },
};
use cmaeg_core::seal::MasterKeyRing;
use futures_util::future::BoxFuture;
use routed_harness::{compose_test_routed, RoutedHarness, RoutedTestDeps};
use std::{
    sync::{Arc, Weak},
    time::Duration,
};

struct UnusedAuthority;
impl Authority for UnusedAuthority {
    fn current<'a>(
        &'a self,
        _: &'a EventIdentity,
    ) -> BoxFuture<'a, Result<Arc<ResolvedChannel>, ExecutionError>> {
        Box::pin(async { panic!("an empty fixture must not execute a target") })
    }
}

fn fixture() -> (RoutedHarness, Weak<UnusedAuthority>) {
    let authority = Arc::new(UnusedAuthority);
    let weak = Arc::downgrade(&authority);
    let registry = ProviderRegistry::parse(r#"[{"slug":"cma_codex","base_url":"http://127.0.0.1:9","kind":"responses_http","paths":{"agent_card":"/.well-known/agent-card.json","binding":"/bindings/{binding_id}","conversation":"/bindings/{binding_id}/conversations/{conversation_id}","responses":"/responses","recovery":{"response":"/responses/{response_id}","events":"/responses/{response_id}/events"}},"max_inflight":8}]"#).unwrap();
    let (sender, _receiver) = tokio::sync::mpsc::channel(8);
    let harness = compose_test_routed(
        RoutedTestDeps {
            records: RecordClient::new("http://127.0.0.1:9", "synthetic-service").unwrap(),
            keys: Arc::new(
                MasterKeyRing::parse(&format!("1:{}", STANDARD.encode([1; 32]))).unwrap(),
            ),
            providers: Arc::new(
                ProviderClient::new(registry, Duration::from_secs(1), Duration::from_secs(1), 8)
                    .unwrap(),
            ),
            authority,
            delivery: Arc::new(ShardedScheduler::new(sender)),
            tracker: TurnTracker::new(Readiness::initialized()),
            custom: CustomDelivery::new("https://gateway.example".into(), Arc::default()),
        },
        Default::default(),
    );
    // These are the handles fixture routers, recovery tests and tool APIs share.
    let _ = (&harness.ingress, &harness.plans, &harness.tool_replies);
    (harness, weak)
}

#[tokio::test]
async fn dropping_the_composition_releases_scheduler_and_executor_dependencies() {
    let (harness, authority) = fixture();
    tokio::task::yield_now().await;
    drop(harness);
    tokio::time::timeout(Duration::from_secs(1), async {
        while authority.upgrade().is_some() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("scheduler and its workers must release their dependencies");
}

#[tokio::test]
async fn explicit_shutdown_joins_the_scheduler_without_aborted_work() {
    let (harness, authority) = fixture();
    harness.stop();
    harness.stopped().await;
    let report = harness.shutdown().await;
    assert_eq!(report.aborted, 0);
    assert_eq!(report.started, 0);
    assert!(authority.upgrade().is_none());
}
