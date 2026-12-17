//! Shared real-Mongo multi-node replica harness for WhatsApp native form tests.
use super::super::{test_support, *};
use crate::{
    auth::AgentCaller,
    channels::resolver::{ChannelResolver, ResolvedChannel},
    delivery::{
        durable::DeliveryCoordinator,
        intents::{DeliveryCommand, IntentReceipt},
        router::ShardedScheduler,
    },
    ingress::{
        routing_plan::{self, fixture, OrdinaryPlan, RoutingOptions},
        routing_store::{AdmittedPlan, Candidate, StoredTarget},
        whatsapp::{self, VerifiedWhatsappMessage},
    },
    interactions::{Card, InteractionStore},
    providers::{OutputItem, ProviderClient, ProviderRegistry, RecoveryEvent, ResponsesEvent},
    replicas::mongo_fixture::{Fixture, Node},
    whatsapp::{
        forms::{
            compile,
            service::{FormPreparationState, Forms},
            test_fixture::{message as form_message, Graph, Management},
        },
        tests::{credentials, envelope, source, text},
        webhook, Client as WhatsappClient,
    },
};
use cmaeg_core::{
    channel::Source,
    ids::IdempotencyKey,
    seal::{event_ref::activity_digest, EventRef, EventRefPayload},
};
use serde_json::json;
use std::{
    collections::BTreeSet,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::mpsc;

pub(in crate::turns::routed) struct FormReplicaHarness {
    pub database: Fixture,
    pub nodes: Vec<Node>,
    pub plan: AdmittedPlan,
    pub channel: Arc<ResolvedChannel>,
    pub caller: AgentCaller,
    pub graph: Arc<Graph>,
    pub resolvers: Vec<ChannelResolver>,
    pub stores: Vec<Arc<InteractionStore>>,
    pub forms: Vec<Arc<Forms>>,
    pub tools: Vec<Arc<RoutedToolReplies>>,
    pub rx: mpsc::Receiver<DeliveryCommand>,
    pub accepted_answer_receipts: bool,
}

impl FormReplicaHarness {
    pub async fn new(base_port: u16, accepted_answer_receipts: bool) -> Self {
        let database = Fixture::new().await;
        database.enable_whatsapp_flows().await;
        let keys = database.keys();
        let nodes = vec![
            database.node(base_port).await,
            database.node(base_port + 1).await,
        ];
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        let mut channel = fixture::request(
            |value| {
                value["routing"]["default_targets"] = json!(["default"]);
                let mut src = source();
                if let Source::Whatsapp { forms_enabled, .. } = &mut src {
                    *forms_enabled = true;
                }
                value["sources"] = json!([src]);
                let c = credentials();
                value["secrets"]["whatsapp"] = json!({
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
        current.pointer.record_url = nodes[0]
            .records()
            .record_url(current.definition.record_id.as_str())
            .unwrap()
            .to_string();
        current.id = current.pointer.seal_id(&keys).unwrap();
        let routing = current.definition.routing.as_mut().unwrap();
        routing.default_consumer.non_human = Some(true);
        routing.default_consumer.reply.auto_final = Some(true);
        let blob = cmaeg_core::seal::seal_blob(
            &keys,
            &serde_json::to_vec(&channel.definition.to_blob_json()).unwrap(),
        )
        .unwrap();
        nodes[0]
            .records()
            .put(
                &channel.pointer.record_id,
                &channel.definition.owner.subject,
                &blob,
                None,
            )
            .await
            .unwrap();
        let providers = Arc::new(
            ProviderClient::new(
                ProviderRegistry::parse("[]").unwrap(),
                Duration::from_secs(2),
                Duration::from_secs(2),
                2,
            )
            .unwrap(),
        );
        let graph = Arc::new(Graph::default());
        let management = Arc::new(Management::new(
            compile::compile(&form_message()).unwrap().digest,
        ));
        let (tx, rx) = mpsc::channel(8);
        let mut resolvers = Vec::new();
        let mut stores = Vec::new();
        let mut forms = Vec::new();
        let mut tools = Vec::new();
        for node in &nodes {
            let records = node.records();
            let resolver =
                ChannelResolver::new(Arc::new(records.clone()), keys.clone(), Default::default());
            let store = Arc::new(InteractionStore::new(
                records.clone(),
                keys.clone(),
                providers.clone(),
            ));
            let client = WhatsappClient::production()
                .unwrap()
                .with_transport(graph.clone());
            let mut svc = Forms::new(
                records,
                keys.clone(),
                resolver.clone(),
                store.as_ref().clone(),
                client,
                true,
                true,
            );
            svc.provisioner.manager = management.clone();
            let svc = Arc::new(svc);
            let mut journal = node.journal();
            journal.whatsapp_flow_cards = Some(store.clone());
            journal.accepted_answer_receipts = accepted_answer_receipts;
            let mut replies = RoutedToolReplies::new(
                node.plans(),
                journal,
                Arc::new(resolver.clone()),
                DeliveryCoordinator::new(Arc::new(ShardedScheduler::new(tx.clone()))),
            )
            .with_replica_relay()
            .unwrap();
            replies.whatsapp_forms = Some(svc.clone());
            resolvers.push(resolver);
            stores.push(store);
            forms.push(svc);
            tools.push(Arc::new(replies));
        }
        let channel = resolvers[0]
            .resolve_current(channel.id.as_str())
            .await
            .unwrap();
        let caller = AgentCaller {
            key_hash: *channel.consumer_key_hash(None).unwrap(),
        };
        let body = envelope(vec![text("wamid.mongo.orig", "Hello")]);
        let verified = VerifiedWhatsappMessage {
            channel: channel.clone(),
            source: source(),
            message: webhook::extract(&source(), &body).unwrap().remove(0),
            body,
            received: Instant::now(),
            received_at: now,
        };
        let mut request = whatsapp::launch(&verified, None, &keys, now).unwrap();
        request.activity.occurred_at = time::OffsetDateTime::from_unix_timestamp(now)
            .unwrap()
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap();
        let mut ev = request.event_ref.open(&keys, now).unwrap().payload;
        ev.activity_sha256 = Some(activity_digest(&request.activity));
        request.event_ref = EventRef::seal(&ev, &keys).unwrap();
        request.idempotency_key = IdempotencyKey::from_event(&request.activity.event_id);
        let OrdinaryPlan::Routed(planned) = routing_plan::plan(
            &request,
            &keys,
            now,
            RoutingOptions {
                enabled: true,
                attributes_signed: true,
                non_human_providers: &BTreeSet::from(["cma_codex".into()]),
            },
        )
        .unwrap() else {
            panic!("routed plan required")
        };
        let candidate = Candidate::prepare(&request, &planned, b"replica-form", &keys, now)
            .unwrap()
            .with_received_at_ms(now.saturating_mul(1000))
            .unwrap();
        let plan = nodes[0].plans().admit(&candidate).await.unwrap();
        Self {
            database,
            nodes,
            plan,
            channel,
            caller,
            graph,
            resolvers,
            stores,
            forms,
            tools,
            rx,
            accepted_answer_receipts,
        }
    }

    pub fn target(&self) -> &StoredTarget {
        &self.plan.targets[0]
    }
    pub fn event(&self) -> EventRefPayload {
        model::delivery_event(&self.plan, self.target())
    }
    pub fn journal(&self, idx: usize) -> Journal {
        let mut journal = self.nodes[idx].journal();
        journal.whatsapp_flow_cards = Some(self.stores[idx].clone());
        journal.accepted_answer_receipts = self.accepted_answer_receipts;
        journal
    }
    pub fn delivery_with(&self, idx: usize, journal: Journal) -> RoutedDelivery {
        RoutedDelivery::new(
            self.nodes[idx].plans(),
            journal,
            Arc::new(self.resolvers[idx].clone()),
            self.tools[idx].coordinator.clone(),
        )
    }
    pub fn delivery(&self, idx: usize) -> RoutedDelivery {
        self.delivery_with(idx, self.journal(idx))
    }
    pub async fn acquire(&self) -> (usize, Lease) {
        let until = tokio::time::Instant::now() + Duration::from_secs(25);
        loop {
            for (idx, node) in self.nodes.iter().enumerate() {
                if node.worker.is_none() {
                    continue;
                }
                match node
                    .journal()
                    .claim(&self.plan, self.target(), "form-replica")
                    .await
                {
                    Ok(lease) => return (idx, lease),
                    Err(ExecutionError::Busy | ExecutionError::LostLease) => {}
                    Err(error) => panic!("claim refused: {error:?}"),
                }
            }
            assert!(tokio::time::Instant::now() < until, "ownership unavailable");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
    pub async fn accepted(&self) -> (usize, Lease) {
        let (owner, mut lease) = self.acquire().await;
        let journal = self.journal(owner);
        let mut body = test_support::frozen(&self.plan, self.target(), &self.channel, 32);
        body.event_context.event_ref =
            FrozenTurn::event_ref(&self.plan, self.target(), &self.database.keys()).unwrap();
        journal
            .freeze(&mut lease, &self.plan, self.target(), &body)
            .await
            .unwrap();
        journal
            .transition(
                &mut lease,
                Phase::Accepted {
                    response_id: "fixture-response".into(),
                    durable_cursor: None,
                },
            )
            .await
            .unwrap();
        (owner, lease)
    }
    pub async fn prepare_ready(&self, idx: usize) -> (Card, String) {
        let ev = self.event();
        let prep = self.forms[idx]
            .prepare(&self.channel, &ev, &form_message(), "prep-mongo")
            .await
            .unwrap();
        let (card, _) = self.stores[idx]
            .load_whatsapp_flow(&prep.preparation_id)
            .await
            .unwrap();
        let asset_id = &card.native_whatsapp_flow.as_ref().unwrap().asset_registry;
        for _ in 0..5 {
            self.forms[idx].provisioner.advance(asset_id).await.unwrap();
        }
        let FormPreparationState::Ready { preparation_ref } = self.forms[idx]
            .status(&self.channel, &ev)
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
        idx: usize,
        key: &str,
        selector: &str,
    ) -> Result<Option<IntentReceipt>, super::super::FormReplyError> {
        let ev = self.event();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
        self.tools[idx]
            .reply_core(
                self.caller,
                &ev,
                form_message(),
                false,
                Some(key),
                None,
                Some((selector, None, deadline)),
            )
            .await
    }
    pub async fn commit_on_at_clock(
        &self,
        idx: usize,
        key: &str,
        selector: &str,
        clock_secs: i64,
    ) -> Result<Option<IntentReceipt>, super::super::FormReplyError> {
        let mut journal = self.journal(idx);
        journal.clock = Arc::new(move || clock_secs);
        let mut replies = RoutedToolReplies::new(
            self.nodes[idx].plans(),
            journal,
            Arc::new(self.resolvers[idx].clone()),
            self.tools[idx].coordinator.clone(),
        )
        .with_replica_relay()
        .unwrap();
        replies.whatsapp_forms = Some(self.forms[idx].clone());
        let ev = self.event();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
        replies
            .reply_core(
                self.caller,
                &ev,
                form_message(),
                false,
                Some(key),
                None,
                Some((selector, None, deadline)),
            )
            .await
    }
    pub async fn cleanup(self) {
        drop(self.tools);
        drop(self.forms);
        drop(self.nodes);
        self.database.cleanup().await;
    }
}

pub(super) fn auto_effect() -> ReplayEffect {
    ReplayEffect::Reply(Box::new(
        serde_json::from_value(json!({"text":"automatic reply"})).unwrap(),
    ))
}

pub(super) fn primary_frame(sequence: u64, item_id: &str) -> RecoveryEvent {
    let raw = json!({
        "type": "response.output_item.done",
        "sequence_number": sequence,
        "output_index": 0,
        "item": {
            "id": item_id,
            "type": "message",
            "role": "assistant",
            "cmaeg_delivery": "primary_v1",
            "content": [{"type": "output_text", "text": "primary answer"}]
        }
    });
    RecoveryEvent {
        trace_contract: false,
        trace: None,
        response_id: "fixture-response".into(),
        sequence_number: sequence,
        event: ResponsesEvent::OutputItemDone {
            index: 0,
            item: OutputItem::Message {
                id: item_id.into(),
                text_so_far: "primary answer".into(),
            },
        },
        raw,
    }
}
