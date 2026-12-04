use super::{adapter_test_server::HttpServer, scheduler::*, test_support::*, *};
use crate::{
    activity::{ActivityStore, Change, ConsumerState},
    channels::resolver::ResolvedChannel,
    delivery::{durable::DeliveryCoordinator, intents::DeliveryCommand, router::ShardedScheduler},
    http::readiness::Readiness,
    ingress::routing_store::{AdmittedPlan, Candidate, PlanStore, StoredTarget},
    records::RecordClient,
    replicas::{
        mongo_fixture::{Fixture, Node},
        partition_discovery::Frontier,
    },
    turns::TurnTracker,
};
use cmaeg_core::{
    ids::ConversationId,
    seal::{seal_blob, EventRef, MasterKeyRing},
};
use futures_util::future::BoxFuture;
use std::{
    sync::{atomic::AtomicUsize, Arc, Mutex},
    time::Duration,
};
use tokio::sync::mpsc;

struct Builder(Arc<MasterKeyRing>);
impl FrozenTurnBuilder for Builder {
    fn prepare<'a>(
        &'a self,
        plan: &'a AdmittedPlan,
        target: &'a StoredTarget,
        current: &'a ResolvedChannel,
    ) -> BoxFuture<'a, Result<FrozenTurn, ExecutionError>> {
        Box::pin(async move {
            let mut body = frozen(plan, target, current, 32);
            body.event_context.event_ref = FrozenTurn::event_ref(plan, target, &self.0)?;
            Ok(body)
        })
    }
}

pub(super) struct Durable {
    pub database: Fixture,
    pub node: Node,
    pub plan: AdmittedPlan,
    pub current: Arc<Current>,
    pub http: HttpServer,
    pub records: RecordClient,
    admitted_at: i64,
}
impl Durable {
    pub async fn new() -> Self {
        let database = Fixture::new().await;
        let node = database.node(31).await;
        let keys = database.keys();
        let records = database.records("http://127.0.0.1:1").await;
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        let admitted_at = now - 1000;
        let mut request = fixture::request(
            |v| {
                v["routing"]["default_targets"] = serde_json::json!(["default"]);
                v["reply"]["auto_final"] = false.into();
            },
            fixture::message("historical durable recovery"),
        );
        let mut event = request
            .event_ref
            .open(&fixture::keys(), fixture::NOW)
            .unwrap()
            .payload;
        event.expires_at = now - 100;
        event.conversation_id =
            ConversationId::derive(&keys, &request.channel.id, 1, &event.partition_key);
        request.conversation_id = event.conversation_id.clone();
        request.event_ref = EventRef::seal(&event, &keys).unwrap();
        let crate::ingress::routing_plan::OrdinaryPlan::Routed(routed) =
            crate::ingress::routing_plan::plan(
                &request,
                &keys,
                admitted_at,
                crate::ingress::routing_plan::RoutingOptions {
                    enabled: true,
                    attributes_signed: true,
                    non_human_providers: &std::collections::BTreeSet::from(["cma_codex".into()]),
                },
            )
            .unwrap()
        else {
            panic!("routed fixture")
        };
        let candidate =
            Candidate::prepare(&request, &routed, b"historical-source", &keys, admitted_at)
                .unwrap();
        // Seed an admission at its original clock; all ownership operations use Mongo time.
        let plan = node
            .plans()
            .with_clock(Arc::new(move || admitted_at))
            .admit(&candidate)
            .await
            .unwrap();
        records
            .put(
                &request.channel.pointer.record_id,
                &plan.identity.owner,
                &seal_blob(
                    &keys,
                    request
                        .channel
                        .definition
                        .to_blob_json()
                        .to_string()
                        .as_bytes(),
                )
                .unwrap(),
                None,
            )
            .await
            .unwrap();
        let activity = ActivityStore::new(records.clone(), keys);
        activity.received(&request).await.unwrap();
        activity
            .change(
                plan.identity.record_id.as_str(),
                plan.identity.event_id.as_str(),
                &Change::state("default", ConsumerState::Queued, None),
            )
            .await
            .unwrap();
        let current = Arc::new(Current {
            channel: Mutex::new(request.channel),
            calls: AtomicUsize::new(0),
            revoke_at: AtomicUsize::new(usize::MAX),
        });
        let http = HttpServer::start().await;
        http.memory.lock().unwrap().config.mirror_replay_metadata = true;
        Self {
            database,
            node,
            plan,
            current,
            http,
            records,
            admitted_at,
        }
    }
    pub fn target(&self) -> &StoredTarget {
        &self.plan.targets[0]
    }
    pub fn plans(&self) -> PlanStore {
        self.node.plans()
    }
    pub fn activity(&self) -> Arc<ActivityStore> {
        Arc::new(ActivityStore::new(
            self.records.clone(),
            self.database.keys(),
        ))
    }
    pub fn journal(&self) -> Journal {
        self.node.journal().with_activity(self.activity())
    }
    pub fn historical_journal(&self) -> Journal {
        let mut journal = self.node.journal();
        let now = self.admitted_at;
        journal.clock = Arc::new(move || now);
        journal
    }
    pub fn port(&self, journal: Journal) -> Arc<HttpExecutionPort> {
        Arc::new(HttpExecutionPort::new(
            self.http.client(true, Duration::from_secs(2)),
            Arc::new(Builder(self.database.keys())),
            self.plans(),
            journal,
            self.current.clone(),
        ))
    }
    pub fn delivery(&self, journal: Journal) -> (RoutedDelivery, mpsc::Receiver<DeliveryCommand>) {
        let (tx, rx) = mpsc::channel(8);
        (
            RoutedDelivery::new(
                self.plans(),
                journal,
                self.current.clone(),
                DeliveryCoordinator::new(Arc::new(ShardedScheduler::new(tx))),
            ),
            rx,
        )
    }
    pub fn executor(
        &self,
    ) -> (
        Arc<dyn TargetExecutor>,
        mpsc::Receiver<DeliveryCommand>,
        WorkItem,
    ) {
        let journal = self.journal();
        let (delivery, rx) = self.delivery(journal.clone());
        let tools = Arc::new(delivery.tool_replies().with_replica_relay().unwrap());
        let executor = RoutedTargetExecutor::new(
            self.port(journal.clone()),
            delivery,
            TurnTracker::new(Readiness::initialized()),
            &crate::DeliveryConfig::default(),
        );
        let executor = journal
            .effect_executor(
                self.plans(),
                Arc::new(executor),
                tools.replica_effect_executor(),
            )
            .unwrap();
        (
            executor,
            rx,
            WorkItem {
                admitted: None,
                identity: self.plan.identity.clone(),
                target_id: self.target().id.clone(),
            },
        )
    }
    pub async fn discover(&self) {
        self.node.reset_frontier_snapshot().await;
        let frontier = Frontier {
            partitions: self.node.partitions.clone(),
            plans: self.plans(),
        };
        let page = frontier.page(None).await.unwrap();
        assert!(page.issues.is_empty());
        assert!(page
            .plans
            .iter()
            .any(|plan| plan.identity == self.plan.identity));
    }
    pub async fn state(&self) -> TargetState {
        self.journal()
            .read::<TargetState>(&self.target().id)
            .await
            .unwrap()
            .unwrap()
            .0
    }
    pub async fn prepared(&self, phase: Phase) -> Lease {
        let journal = self.historical_journal();
        let mut lease = journal
            .claim(&self.plan, self.target(), "historical-owner")
            .await
            .unwrap();
        if phase != Phase::Pending {
            let current = self.current.channel.lock().unwrap().clone();
            let body = Builder(self.database.keys())
                .prepare(&self.plan, self.target(), &current)
                .await
                .unwrap();
            journal
                .freeze(&mut lease, &self.plan, self.target(), &body)
                .await
                .unwrap();
            journal.transition(&mut lease, phase).await.unwrap();
        }
        lease
    }
    pub async fn consumer(&self) -> ConsumerState {
        let page = self
            .activity()
            .latest(
                &self.plan.identity.owner,
                self.plan.identity.record_id.as_str(),
            )
            .await
            .unwrap();
        page.items[0]
            .consumers
            .iter()
            .find(|consumer| consumer.consumer_id == "default")
            .unwrap()
            .state
            .clone()
    }
    pub async fn cleanup(self) {
        drop(self.node);
        self.database.cleanup().await;
    }
}
