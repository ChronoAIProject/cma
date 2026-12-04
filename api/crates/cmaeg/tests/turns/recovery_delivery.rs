use super::{
    fake_provider::FakeProviderConfig,
    support::{Fixture, TestRecoveryChannel},
};
use cmaeg::{
    delivery::{
        custom::CustomDelivery,
        webhook_client::{TransportError, WebhookClient, WebhookTransport},
    },
    ingress::launch::{LaunchOutcome, TurnLauncher},
};
use cmaeg_core::channel::{Secret, Sink};
use futures_util::future::BoxFuture;
use reqwest::{header::HeaderMap, Url};
use std::{
    net::SocketAddr,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
};
use tokio::sync::Semaphore;

#[tokio::test]
async fn recovery_denied_before_get_preserves_custody_without_reading_or_sending() {
    denied(true, false).await;
}
#[tokio::test]
async fn recovery_denied_before_delivery_preserves_custody_without_sending() {
    denied(false, false).await;
}
#[tokio::test]
async fn recovery_denied_with_a_full_queue_does_not_wait_for_delivery_capacity() {
    denied(false, true).await;
}

async fn denied(before_get: bool, full_queue: bool) {
    let gate = Arc::new(Semaphore::new(0));
    let mut fixture = Fixture::new(
        FakeProviderConfig {
            response_gate: before_get.then(|| gate.clone()),
            terminal_gate: (!before_get).then(|| gate.clone()),
            ..Default::default()
        },
        Default::default(),
        4,
    )
    .await;
    let request = fixture.request("revoked");
    assert!(matches!(
        fixture.runner.launch(request.clone()).await,
        LaunchOutcome::Admitted { .. }
    ));
    if before_get {
        fixture.wait_for_posts(1).await;
    } else {
        fixture.fake.wait_for_reads(2).await;
    }
    if full_queue {
        for _ in 0..fixture.delivery_commands.capacity() {
            fixture
                .delivery_commands
                .try_send(cmaeg::delivery::intents::DeliveryCommand::RetireStream {
                    turn: Arc::new(request.clone()),
                })
                .unwrap();
        }
    }
    *fixture.recovery_channel.0.lock().unwrap() = None;
    gate.add_permits(1);
    fixture.cma.routed_phase(&fixture.keys, "accepted").await;
    fixture.runner.stop();
    fixture.runner.stopped().await;
    let mut observed = 0;
    while let Ok(command) = fixture.outcomes.try_recv() {
        assert!(matches!(
            command,
            cmaeg::delivery::intents::DeliveryCommand::RetireStream { .. }
        ));
        observed += 1;
    }
    assert_eq!(observed, if full_queue { 64 } else { 0 });
    assert_eq!(
        fixture
            .fake
            .log()
            .iter()
            .filter(|c| c.method == "GET")
            .count(),
        if before_get { 0 } else { 2 }
    );
    assert_eq!(fixture.fake.admitted().len(), 1);
}

#[tokio::test]
async fn recovered_webhook_rechecks_current_sink_after_dns_before_post() {
    for remove_sink in [false, true] {
        let mut fixture = Fixture::new(Default::default(), Default::default(), 4).await;
        let definition = &mut Arc::make_mut(&mut fixture.channel).definition;
        definition.sources = vec![serde_json::from_value(
            serde_json::json!({"type":"custom","auth":{"type":"hmac","key_id":"key-1"}}),
        )
        .unwrap()];
        definition.reply.sinks = vec![Sink::ResultWebhook {
            url: "https://result.example/hook".into(),
            hmac_key_id: "key-1".into(),
        }];
        definition
            .secrets
            .hmac_secrets
            .push(("key-1".into(), Secret::new("test-signing-value")));
        *fixture.recovery_channel.0.lock().unwrap() = Some(fixture.channel.clone());
        let transport = Arc::new(Transport {
            authority: fixture.recovery_channel.clone(),
            remove_sink,
            resolutions: AtomicUsize::new(0),
            posts: Mutex::default(),
        });
        let mut custom = CustomDelivery::new("https://gateway.example".into(), Arc::default());
        custom.webhooks = WebhookClient::with_transport(transport.clone());
        fixture.routed_deps.custom = custom;
        fixture.runner = fixture.with_preparation(Default::default());
        assert!(matches!(
            fixture
                .runner
                .launch(fixture.custom_recovery_request("webhook"))
                .await,
            LaunchOutcome::Admitted { .. }
        ));
        fixture.terminal().await.assert_completed();
        assert_eq!(transport.resolutions.load(Ordering::SeqCst), 1);
        assert_eq!(
            transport.posts.lock().unwrap().len(),
            usize::from(!remove_sink)
        );
        assert_eq!(fixture.fake.admitted().len(), 1);
    }
}

#[tokio::test]
async fn recovery_refuses_a_removed_credential_between_snapshot_and_replay() {
    let gate = Arc::new(Semaphore::new(0));
    let fixture = Fixture::new(
        FakeProviderConfig {
            snapshot_gate: Some(gate.clone()),
            ..Default::default()
        },
        Default::default(),
        4,
    )
    .await;
    assert!(matches!(
        fixture
            .runner
            .launch(fixture.request("removed-credential"))
            .await,
        LaunchOutcome::Admitted { .. }
    ));
    fixture.fake.wait_for_reads(1).await;
    let mut current = (*fixture.channel).clone();
    current.definition.secrets.provider_credential = None;
    *fixture.recovery_channel.0.lock().unwrap() = Some(Arc::new(current));
    gate.add_permits(1);
    fixture.runner.stop();
    fixture.runner.stopped().await;
    assert_eq!(
        fixture
            .fake
            .log()
            .iter()
            .filter(|c| c.method == "GET")
            .count(),
        1
    );
    assert_eq!(fixture.fake.admitted().len(), 1);
}

#[tokio::test]
async fn recovery_preserves_terminal_failures_and_rejects_unrelated_snapshots() {
    for status in ["failed", "incomplete"] {
        let mut fixture = Fixture::new(
            FakeProviderConfig {
                recovery_status: Some(status),
                ..Default::default()
            },
            Default::default(),
            4,
        )
        .await;
        assert!(matches!(
            fixture
                .runner
                .launch(fixture.request("terminal-reason"))
                .await,
            LaunchOutcome::Admitted { .. }
        ));
        let result = fixture.terminal().await;
        result.assert_completed();
        assert_eq!(
            result.replies,
            [cmaeg::DeliveryConfig::default().failure_text]
        );
        assert_eq!(fixture.fake.admitted().len(), 1);
    }
    let mut fixture = Fixture::new(
        FakeProviderConfig {
            recovery_wrong_metadata: true,
            ..Default::default()
        },
        Default::default(),
        4,
    )
    .await;
    assert!(matches!(
        fixture
            .runner
            .launch(fixture.request("wrong-identity"))
            .await,
        LaunchOutcome::Admitted { .. }
    ));
    fixture.fake.wait_for_reads(3).await;
    fixture.runner.stop();
    fixture.runner.stopped().await;
    assert!(fixture.outcomes.try_recv().is_err());
    assert!(fixture
        .fake
        .log()
        .iter()
        .filter(|c| c.method == "GET")
        .all(|c| !c.path.ends_with("/events")));
    assert_eq!(fixture.fake.admitted().len(), 1);
}

struct Transport {
    authority: Arc<TestRecoveryChannel>,
    remove_sink: bool,
    resolutions: AtomicUsize,
    posts: Mutex<Vec<String>>,
}

impl WebhookTransport for Transport {
    fn resolve(&self, _url: Url) -> BoxFuture<'_, Result<Vec<SocketAddr>, TransportError>> {
        Box::pin(async {
            self.resolutions.fetch_add(1, Ordering::SeqCst);
            let mut authority = self.authority.0.lock().unwrap();
            let mut channel = (**authority.as_ref().unwrap()).clone();
            if self.remove_sink {
                channel.definition.reply.sinks.clear();
            }
            *authority = Some(Arc::new(channel));
            Ok(vec!["8.8.8.8:443".parse().unwrap()])
        })
    }

    fn post(
        &self,
        url: Url,
        _addresses: Vec<SocketAddr>,
        _headers: HeaderMap,
        _body: Arc<Vec<u8>>,
    ) -> BoxFuture<'_, Result<u16, TransportError>> {
        Box::pin(async move {
            self.posts.lock().unwrap().push(url.path().into());
            Ok(200)
        })
    }
}
