//! Shared composition of the production routed pipeline over HTTP test records.
use cmaeg::{
    delivery::{custom::CustomDelivery, durable::DeliveryCoordinator, router::DeliverySink},
    ingress::{
        launch::{LaunchOutcome, LaunchRequest, TurnLauncher},
        routed::RoutedIngress,
        routing_store::PlanStore,
    },
    media::{prepare::PrepareConfig, service::MediaService},
    providers::ProviderClient,
    records::RecordClient,
    turns::{
        routed::{
            scheduler::{ScheduleConfig, ScheduleReport, Scheduler},
            Authority, HttpExecutionPort, Journal, ProductionFrozenTurnBuilder, RoutedDelivery,
            RoutedTargetExecutor, RoutedToolReplies,
        },
        TurnTracker,
    },
    DeliveryConfig, MediaToolProviders,
};
use cmaeg_core::seal::MasterKeyRing;
use futures_util::future::BoxFuture;
use std::{sync::Arc, time::Duration};
use tokio::{sync::watch, task::JoinHandle};

#[derive(Clone)]
pub struct RoutedTestDeps {
    pub records: RecordClient,
    pub keys: Arc<MasterKeyRing>,
    pub providers: Arc<ProviderClient>,
    pub authority: Arc<dyn Authority>,
    pub delivery: Arc<dyn DeliverySink>,
    pub tracker: Arc<TurnTracker>,
    pub custom: CustomDelivery,
}

#[derive(Clone)]
pub struct RoutedTestConfig {
    pub schedule: ScheduleConfig,
    pub turns: cmaeg::TurnConfig,
    pub delivery: DeliveryConfig,
    pub media: Option<Arc<MediaService>>,
    pub prepare: PrepareConfig,
    pub media_tool_providers: Arc<MediaToolProviders>,
    pub sync_delivery: bool,
}

impl Default for RoutedTestConfig {
    fn default() -> Self {
        Self {
            schedule: ScheduleConfig {
                drain_timeout: Duration::from_secs(5),
                ..Default::default()
            },
            turns: Default::default(),
            delivery: Default::default(),
            media: None,
            prepare: Default::default(),
            media_tool_providers: Arc::default(),
            sync_delivery: true,
        }
    }
}

pub struct RoutedHarness {
    pub ingress: Arc<RoutedIngress>,
    pub plans: PlanStore,
    pub tool_replies: Arc<RoutedToolReplies>,
    stop: watch::Sender<bool>,
    worker: Option<JoinHandle<ScheduleReport>>,
}

pub fn compose_test_routed(deps: RoutedTestDeps, config: RoutedTestConfig) -> RoutedHarness {
    let mut plans = PlanStore::new(deps.records.clone(), deps.keys.clone());
    let journal = Journal::new(deps.records, deps.keys.clone())
        .with_busy_retry_max(config.turns.busy_retry_max)
        .with_turn_timeout(config.turns.turn_timeout)
        .with_observer(deps.custom.activity.clone());
    journal.order_admission(&mut plans);
    let replay_providers = deps
        .providers
        .response_recovery_providers()
        .into_iter()
        .collect();
    let builder = ProductionFrozenTurnBuilder::new(deps.providers.clone(), deps.keys.clone())
        .with_media(config.media, config.prepare)
        .with_media_tool_providers(config.media_tool_providers);
    let port = Arc::new(HttpExecutionPort::new(
        deps.providers,
        Arc::new(builder),
        plans.clone(),
        journal.clone(),
        deps.authority.clone(),
    ));
    let coordinator = DeliveryCoordinator::new(deps.delivery).with_custom_stream(deps.custom);
    let delivery = RoutedDelivery::new(plans.clone(), journal, deps.authority, coordinator);
    let tool_replies = Arc::new(delivery.tool_replies());
    let executor = Arc::new(RoutedTargetExecutor::new(
        port,
        delivery,
        deps.tracker.clone(),
        &config.delivery,
    ));
    let (scheduler, schedule) =
        Scheduler::new(Arc::new(plans.clone()), executor, config.schedule).unwrap();
    let ingress = Arc::new(
        RoutedIngress::new(
            plans.clone(),
            schedule,
            deps.keys,
            Default::default(),
            Default::default(),
            replay_providers,
        )
        .with_tracker(deps.tracker)
        .with_sync_delivery(config.sync_delivery),
    );
    let (stop, stopped) = watch::channel(false);
    let worker = Some(tokio::spawn(scheduler.run(stopped)));
    RoutedHarness {
        ingress,
        plans,
        tool_replies,
        stop,
        worker,
    }
}

impl TurnLauncher for RoutedHarness {
    fn launch(&self, request: LaunchRequest) -> BoxFuture<'_, LaunchOutcome> {
        Box::pin(async move { self.ingress.admit_activity(&request).await })
    }
}

impl RoutedHarness {
    pub fn stop(&self) {
        let _ = self.stop.send(true);
    }

    pub async fn stopped(&self) {
        tokio::time::timeout(Duration::from_secs(10), async {
            while self
                .worker
                .as_ref()
                .is_some_and(|worker| !worker.is_finished())
            {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("routed scheduler stopped");
    }

    /// Await scheduler shutdown when a test needs proof that every worker exited.
    pub async fn shutdown(mut self) -> ScheduleReport {
        let _ = self.stop.send(true);
        self.worker.take().unwrap().await.unwrap()
    }
}

impl Drop for RoutedHarness {
    fn drop(&mut self) {
        let _ = self.stop.send(true);
        if let Some(worker) = &self.worker {
            // Dropping Scheduler::run also aborts its scanner and worker JoinSet.
            worker.abort();
        }
    }
}

/// Confirm a synthetic sink receipt after the real routed delivery gate admits it.
#[allow(dead_code)]
pub async fn confirm_delivery(command: cmaeg::delivery::intents::DeliveryCommand) {
    use cmaeg::delivery::intents::{DeliveryCommand, DeliveryOutcome, IntentReceipt};
    use cmaeg_core::message::{RenderingOutcome, RenderingReport};
    let receipt = match command {
        DeliveryCommand::DurableReply(reply) => {
            let route = match &reply.event.reply {
                cmaeg_core::seal::ReplyAddress::NyxidRelay { route_id, .. } => route_id.as_str(),
                cmaeg_core::seal::ReplyAddress::Telegram { chat_id, .. } => chat_id.as_str(),
                _ => "",
            };
            let _ticket = reply
                .gate
                .enter_route(route)
                .await
                .expect("routed send authorized");
            let _attempt = reply
                .gate
                .attempt()
                .await
                .expect("routed attempt authorized");
            assert!(
                reply.gate.commit(),
                "routed send commits before confirmation"
            );
            reply.receipt
        }
        DeliveryCommand::Reply { receipt, .. } => receipt,
        other => panic!("expected routed reply intent, got {other:?}"),
    };
    let _ = receipt.send(IntentReceipt {
        message_parts: vec![],
        message_ref: None,
        rendering: RenderingReport {
            outcome: RenderingOutcome::Rendered,
            blocks: vec![],
        },
        delivery: DeliveryOutcome::Confirmed {
            platform_message_id: Some("fixture-message".into()),
        },
    });
}

#[allow(dead_code)]
pub fn providers(base: &str, slugs: &[&str], capacity: usize) -> Arc<ProviderClient> {
    use serde_json::json;
    let entries: Vec<_> = slugs.iter().map(|slug| json!({
        "slug":slug,"base_url":base,"kind":"responses_http","max_inflight":capacity,
        "paths":{"agent_card":"/.well-known/agent-card.json","binding":"/api/v1/cmaeg/bindings/{binding_id}",
        "conversation":"/api/v1/cmaeg/bindings/{binding_id}/conversations/{conversation_id}","responses":"/api/v2/responses",
        "recovery":{"response":"/api/v2/responses/{response_id}","events":"/api/v2/responses/{response_id}/events"}}
    })).collect();
    Arc::new(
        ProviderClient::new(
            cmaeg::providers::ProviderRegistry::parse(&json!(entries).to_string()).unwrap(),
            Duration::from_secs(1),
            Duration::from_secs(2),
            capacity,
        )
        .unwrap(),
    )
}
