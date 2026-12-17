use super::{compile, service::*, test_fixture::*};
use crate::auth::AgentCaller;
use crate::channels::resolver::{ChannelResolver, ResolvedChannel};
use crate::delivery::{durable::*, intents::*, router::ShardedScheduler};
use crate::http::readiness::Readiness;
use crate::ingress::routing_plan::{self, fixture, OrdinaryPlan, RoutingOptions};
use crate::ingress::routing_store::{test_server::*, AdmittedPlan, Candidate, StoredTarget};
use crate::ingress::whatsapp::{self, VerifiedWhatsappMessage};
use crate::interactions::{whatsapp_native_fixture::now, Card, InteractionStore};
use crate::tools::ToolsState;
use crate::turns::{routed::adapter_test_server::HttpServer, routed::scheduler::*, routed::*, *};
use crate::whatsapp::{tests::*, webhook, Client};
use crate::DeliveryConfig;
use cmaeg_core::channel::Source;
use cmaeg_core::ids::IdempotencyKey;
use cmaeg_core::problem::Problem;
use cmaeg_core::seal::{event_ref::activity_digest, EventRef};
use serde_json::json;
use std::sync::{atomic::Ordering, Arc};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

pub(super) type FreshExecutor = (
    RoutedTargetExecutor,
    Arc<TurnTracker>,
    mpsc::Receiver<DeliveryCommand>,
);

pub(crate) struct ServiceInstance {
    pub tools: ToolsState,
    pub tracker: Arc<TurnTracker>,
    pub delivery: RoutedDelivery,
    pub routed: Arc<RoutedToolReplies>,
    pub rx: mpsc::Receiver<DeliveryCommand>,
}

pub(crate) struct SuppressionHarness {
    pub server: Server,
    pub http: HttpServer,
    pub plan: AdmittedPlan,
    pub target_index: usize,
    pub event_ref: EventRef,
    pub caller: AgentCaller,
    pub other_caller: AgentCaller,
    pub other_event_ref: EventRef,
    pub forms: Arc<Forms>,
    pub management: Arc<Management>,
    pub graph: Arc<Graph>,
    pub store: Arc<InteractionStore>,
    pub resolver: ChannelResolver,
    pub accepted_answer_receipts: bool,
    pub instance_a: ServiceInstance,
    pub instance_b: ServiceInstance,
}

impl SuppressionHarness {
    pub async fn new(named: bool) -> Self {
        let server = Server::start().await;
        let current_now = now();
        server.memory.clock.store(current_now + 5, Ordering::SeqCst);
        let http = HttpServer::start().await;
        http.memory.lock().unwrap().config.replay_frames = Some(vec![
            json!({"type":"response.created","sequence_number":0,"response":{"id":"resp_accepted","object":"response","status":"queued","conversation":{"id":"agt_native"},"metadata":{},"output":[]}}),
            json!({"type":"response.output_text.delta","sequence_number":1,"item_id":"m","delta":"auto "}),
            json!({"type":"response.output_text.delta","sequence_number":2,"item_id":"m","delta":"final"}),
            json!({"type":"response.completed","sequence_number":3,"response":{"id":"resp_accepted","object":"response","status":"completed","conversation":{"id":"agt_native"},"metadata":{},"output":[]}}),
        ]);
        let keys = Arc::new(fixture::keys());
        let mut channel = fixture::request(
            |v| {
                fixture::targets(v);
                let mut src = source();
                if let Source::Whatsapp { forms_enabled, .. } = &mut src {
                    *forms_enabled = true;
                }
                let c = credentials();
                v["sources"] = json!([src]);
                v["secrets"]["whatsapp"] = json!({
                    "app_secret": c.app_secret.as_str(),
                    "access_token": c.access_token.as_str(),
                    "verify_token": c.verify_token.as_str()
                });
            },
            fixture::message("unused"),
        )
        .channel;
        let current = Arc::make_mut(&mut channel);
        current.definition.record_id = uuid::Uuid::new_v4().to_string().parse().unwrap();
        current.pointer.record_id = current.definition.record_id.clone();
        current.pointer.record_url = server
            .records
            .record_url(current.definition.record_id.as_str())
            .unwrap()
            .to_string();
        current.id = current.pointer.seal_id(&keys).unwrap();
        let routing = current.definition.routing.as_mut().unwrap();
        routing.default_consumer.non_human = Some(true);
        routing.default_consumer.reply.auto_final = Some(true);
        for c in &mut routing.consumers {
            c.non_human = Some(true);
            c.reply.auto_final = Some(true);
        }
        let blob = cmaeg_core::seal::seal_blob(
            &keys,
            &serde_json::to_vec(&channel.definition.to_blob_json()).unwrap(),
        )
        .unwrap();
        server.memory.channels.lock().unwrap().insert(
            channel.definition.record_id.to_string(),
            Row {
                owner: channel.definition.owner.subject.clone(),
                blob,
                expiry: i64::MAX,
                version: 1,
            },
        );
        let resolver = ChannelResolver::new(
            Arc::new(server.records.clone()),
            keys.clone(),
            Default::default(),
        );
        let channel = resolver.resolve_current(channel.id.as_str()).await.unwrap();
        let body = envelope(vec![text("wamid.original", "Hello")]);
        let verified = VerifiedWhatsappMessage {
            channel: channel.clone(),
            source: source(),
            message: webhook::extract(&source(), &body).unwrap().remove(0),
            body,
            received: Instant::now(),
            received_at: current_now,
        };
        let mut request = whatsapp::launch(&verified, None, &keys, current_now).unwrap();
        request.activity.occurred_at = time::OffsetDateTime::from_unix_timestamp(current_now)
            .unwrap()
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap();
        let mut base_event = request.event_ref.open(&keys, current_now).unwrap().payload;
        base_event.activity_sha256 = Some(activity_digest(&request.activity));
        request.event_ref = EventRef::seal(&base_event, &keys).unwrap();
        request.idempotency_key = IdempotencyKey::from_event(&request.activity.event_id);
        let OrdinaryPlan::Routed(planned) = routing_plan::plan(
            &request,
            &keys,
            current_now,
            RoutingOptions {
                enabled: true,
                attributes_signed: true,
                non_human_providers: &Default::default(),
            },
        )
        .unwrap() else {
            panic!("routed plan required")
        };
        let candidate = Candidate::prepare(
            &request,
            &planned,
            b"verified fixture body",
            &keys,
            current_now,
        )
        .unwrap()
        .with_received_at_ms(current_now.saturating_mul(1000))
        .unwrap();
        let plan = server.store().admit(&candidate).await.unwrap();
        let target_index = plan
            .targets
            .iter()
            .position(|t| t.launch.consumer.is_default() != named)
            .unwrap();
        let other_index = 1 - target_index;
        let event_ref = EventRef::seal(&plan.targets[target_index].launch.event, &keys).unwrap();
        let other_event_ref =
            EventRef::seal(&plan.targets[other_index].launch.event, &keys).unwrap();
        let default_caller = AgentCaller {
            key_hash: *channel.consumer_key_hash(None).unwrap(),
        };
        let named_c = &plan.targets[if named { target_index } else { other_index }]
            .launch
            .consumer;
        let named_caller = AgentCaller {
            key_hash: *channel.consumer_key_hash(Some(named_c)).unwrap(),
        };
        let (caller, other_caller) = if named {
            (named_caller, default_caller)
        } else {
            (default_caller, named_caller)
        };
        let store = Arc::new(InteractionStore::new(
            server.records.clone(),
            keys.clone(),
            http.client(true, Duration::from_secs(2)),
        ));
        let graph = Arc::new(Graph::default());
        let client = Client::production().unwrap().with_transport(graph.clone());
        let mut forms = Forms::new(
            server.records.clone(),
            keys.clone(),
            resolver.clone(),
            store.as_ref().clone(),
            client,
            true,
            true,
        );
        let management = Arc::new(Management::new(
            compile::compile(&message()).unwrap().digest,
        ));
        forms.provisioner.manager = management.clone();
        let forms = Arc::new(forms);
        let mk = || {
            let journal = make_journal(&server, &keys, Some(&store), false);
            build_instance(&server, &http, &resolver, &keys, &forms, journal)
        };
        let (instance_a, instance_b) = (mk(), mk());
        Self {
            server,
            http,
            plan,
            target_index,
            event_ref,
            caller,
            other_caller,
            other_event_ref,
            forms,
            management,
            graph,
            store,
            resolver,
            accepted_answer_receipts: false,
            instance_a,
            instance_b,
        }
    }

    pub fn enable_primary_answers(&mut self) {
        self.accepted_answer_receipts = true;
        self.instance_a = self.new_instance();
        self.instance_b = self.new_instance();
    }
    pub fn journal(&self) -> Journal {
        self.journal_with_cards(Some(&self.store))
    }
    pub fn journal_with_cards(&self, cards: Option<&Arc<InteractionStore>>) -> Journal {
        make_journal(
            &self.server,
            &Arc::new(fixture::keys()),
            cards,
            self.accepted_answer_receipts,
        )
    }
    pub fn new_instance(&self) -> ServiceInstance {
        let keys = Arc::new(fixture::keys());
        build_instance(
            &self.server,
            &self.http,
            &self.resolver,
            &keys,
            &self.forms,
            self.journal(),
        )
    }
    pub fn target(&self) -> &StoredTarget {
        &self.plan.targets[self.target_index]
    }
    pub fn work(&self) -> WorkItem {
        WorkItem {
            admitted: None,
            identity: self.plan.identity.clone(),
            target_id: self.target().id.clone(),
        }
    }
    pub fn fresh_executor_with(&self, journal: Journal) -> FreshExecutor {
        let (tx, rx) = mpsc::channel(8);
        let auth = Arc::new(self.resolver.clone());
        let delivery = RoutedDelivery::new(
            self.server.store(),
            journal.clone(),
            auth.clone(),
            DeliveryCoordinator::new(Arc::new(ShardedScheduler::new(tx))),
        );
        let port = Arc::new(HttpExecutionPort::new(
            self.http.client(true, Duration::from_secs(5)),
            Arc::new(FixedBuilder),
            self.server.store(),
            journal,
            auth,
        ));
        let tracker = TurnTracker::new(Readiness::initialized());
        (
            RoutedTargetExecutor::new(port, delivery, tracker.clone(), &DeliveryConfig::default()),
            tracker,
            rx,
        )
    }
    pub fn fresh_executor(&self) -> FreshExecutor {
        self.fresh_executor_with(self.journal())
    }
    pub async fn accept_turn(&self) {
        let (mut executor, _, _) = self.fresh_executor();
        executor.frame_limit = 1;
        assert!(matches!(
            executor.execute(&self.work()).await,
            Disposition::Retry(_)
        ));
    }
    pub async fn claim_accepted(&self) -> (Lease, FrozenTurn) {
        let port = HttpExecutionPort::new(
            self.http.client(true, Duration::from_secs(5)),
            Arc::new(FixedBuilder),
            self.server.store(),
            self.journal(),
            Arc::new(self.resolver.clone()),
        );
        let DispatchOutcome::Replay { lease, body, .. } = Arc::new(port)
            .dispatcher()
            .dispatch(&self.plan.identity, &self.target().id, "instance-b-worker")
            .await
            .unwrap()
        else {
            panic!("expected accepted replay lease")
        };
        (*lease, *body)
    }
    pub async fn prepare_ready(&self) -> (Card, String) {
        let prep = self
            .instance_a
            .tools
            .prepare_form_reply(self.caller, &self.event_ref, message(), "prep-key")
            .await
            .unwrap();
        let (card, _) = self
            .store
            .load_whatsapp_flow(&prep.preparation_id)
            .await
            .unwrap();
        let asset_id = &card.native_whatsapp_flow.as_ref().unwrap().asset_registry;
        for _ in 0..5 {
            self.forms.provisioner.advance(asset_id).await.unwrap();
        }
        let FormPreparationState::Ready { preparation_ref } = self
            .instance_a
            .tools
            .read_form_preparation(self.caller, &self.event_ref)
            .await
            .unwrap()
            .state
        else {
            panic!("form not ready")
        };
        (card, preparation_ref)
    }
    pub async fn commit_on(
        &self,
        instance: &ServiceInstance,
        key: &str,
        selector: &str,
    ) -> Result<IntentReceipt, Problem> {
        instance
            .tools
            .reply_with_preparation(
                self.caller,
                &self.event_ref,
                message(),
                Some(key),
                Some(selector),
            )
            .await
    }
    pub fn advance_clock(&self, secs: i64) {
        self.server.memory.clock.fetch_add(secs, Ordering::SeqCst);
    }
    pub fn guard_record_id(&self) -> String {
        identifier(&("ordinary-route-reply-guard-v1", &self.target().id))
    }
    pub fn operation_record_id(&self, selector: &str) -> String {
        let op = super::hash(&("whatsapp-form-reply-v1", &self.target().id, selector));
        identifier(&("ordinary_route_tool_operation_v1", &self.target().id, op))
    }
    pub async fn stored_target_state(&self) -> TargetState {
        let row = self.server.memory.rows.lock().unwrap()[&self.target().id].clone();
        let opened =
            cmaeg_core::seal::open_interaction(&fixture::keys(), &self.target().id, &row.blob)
                .unwrap();
        serde_json::from_slice(&opened.payload).unwrap()
    }
}

pub(crate) async fn next_durable_reply(
    rx: &mut mpsc::Receiver<DeliveryCommand>,
) -> Box<DurableReply> {
    let DeliveryCommand::DurableReply(reply) = rx.recv().await.expect("expected durable delivery")
    else {
        panic!("expected DurableReply");
    };
    reply
}

pub(crate) fn confirmed_receipt(id: &str) -> IntentReceipt {
    crate::delivery::durable::receipt_for(DeliveryOutcome::Confirmed {
        platform_message_id: Some(id.into()),
    })
}

pub(crate) fn auto_final_effect() -> crate::turns::routed::ReplayEffect {
    crate::turns::routed::ReplayEffect::Reply(Box::new(
        serde_json::from_value(json!({"text":"automatic final answer"})).unwrap(),
    ))
}

pub(super) fn terminal_frame(sequence: u64) -> crate::providers::RecoveryEvent {
    crate::turns::routed::test_support::recovery_frame("resp_accepted", sequence, true)
}

fn make_journal(
    server: &Server,
    keys: &Arc<cmaeg_core::seal::MasterKeyRing>,
    cards: Option<&Arc<InteractionStore>>,
    primary: bool,
) -> Journal {
    let mut j = Journal::new(server.records.clone(), keys.clone());
    j.whatsapp_flow_cards = cards.cloned();
    j.accepted_answer_receipts = primary;
    let (s, m) = (server.memory.clock.clone(), server.memory.clock.clone());
    j.clock = Arc::new(move || s.load(Ordering::SeqCst));
    j.clock_ms = Arc::new(move || m.load(Ordering::SeqCst).saturating_mul(1000));
    j
}

fn build_instance(
    server: &Server,
    http: &HttpServer,
    resolver: &ChannelResolver,
    keys: &Arc<cmaeg_core::seal::MasterKeyRing>,
    forms: &Arc<Forms>,
    journal: Journal,
) -> ServiceInstance {
    let (tx, rx) = mpsc::channel(8);
    let sink = Arc::new(ShardedScheduler::new(tx));
    let delivery = RoutedDelivery::new(
        server.store(),
        journal,
        Arc::new(resolver.clone()),
        DeliveryCoordinator::new(sink.clone()),
    );
    let mut routed = delivery.tool_replies();
    routed.whatsapp_forms = Some(forms.clone());
    let routed = Arc::new(routed);
    let tracker = TurnTracker::new(Readiness::initialized());
    let mut tools = crate::tools::reply_targets::native_fixture::native_state::state(
        server.records.clone(),
        keys.clone(),
        http,
    );
    tools.native_whatsapp_forms = Some(forms.clone());
    tools.resolver = resolver.clone();
    tools.delivery = sink;
    tools.routed_replies = Some(routed.clone());
    tools.tracker = tracker.clone();
    ServiceInstance {
        tools,
        tracker,
        delivery,
        routed,
        rx,
    }
}

struct FixedBuilder;
impl FrozenTurnBuilder for FixedBuilder {
    fn prepare<'a>(
        &'a self,
        plan: &'a AdmittedPlan,
        target: &'a StoredTarget,
        current: &'a ResolvedChannel,
    ) -> futures_util::future::BoxFuture<'a, Result<FrozenTurn, crate::turns::routed::ExecutionError>>
    {
        let turn = crate::turns::routed::test_support::frozen(plan, target, current, 16);
        Box::pin(async move { Ok(turn) })
    }
}

fn identifier(seed: &impl serde::Serialize) -> String {
    let bytes = serde_json::to_vec(&("ordinary-route-execution-body-v1", seed)).unwrap();
    let digest = ring::digest::digest(&ring::digest::SHA256, &bytes);
    let mut raw: [u8; 16] = digest.as_ref()[..16].try_into().unwrap();
    raw[6] = (raw[6] & 0x0f) | 0x40;
    raw[8] = (raw[8] & 0x3f) | 0x80;
    uuid::Uuid::from_bytes(raw).to_string()
}
