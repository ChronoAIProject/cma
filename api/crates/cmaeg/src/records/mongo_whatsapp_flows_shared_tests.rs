//! Authenticated Mongo contract for shared-schema wildcard grants vs isolated Unprovisioned.
use super::super::*;
use crate::{
    auth::{AgentCaller, CreatorAuthenticator},
    channels::resolver::{ChannelResolver, ResolvedChannel},
    delivery::{custom::CustomDelivery, durable::DeliveryCoordinator, router::ShardedScheduler},
    http::{readiness::Readiness, ManagementState},
    ingress::{
        routing_plan::{self, fixture, OrdinaryPlan, RoutingOptions},
        routing_store::{AdmittedPlan, Candidate, PlanStore, StoredTarget},
        whatsapp::{self, VerifiedWhatsappMessage},
    },
    interactions::InteractionStore,
    providers::{ProviderClient, ProviderRegistry},
    records::{RecordClient, RecordKind},
    serve_routed::{compose, start_workers, tests::config as routed_config, Deps},
    turns::{
        routed::{
            adapter_test_server::HttpServer,
            scheduler::{Disposition, TargetExecutor, WorkItem},
            AnswerReceiptLookup, ExecutionError, FrozenTurn, FrozenTurnBuilder, HttpExecutionPort,
            Journal, RoutedDelivery, RoutedTargetExecutor,
        },
        TurnTracker,
    },
    whatsapp::{
        forms::{
            compile,
            service::{FormPreparationState, Forms},
            suppression_fixture::{confirmed_receipt, next_durable_reply},
            test_fixture::{message as form_message, Graph, Management},
        },
        tests::{credentials, envelope, source, text},
        webhook, Client as WhatsappClient,
    },
    DeliveryConfig,
};
use cma_service_auth::mongodb_authority::MongoAuthorityMode::SharedSchema;
use cmaeg_core::{
    channel::Source,
    ids::IdempotencyKey,
    seal::{event_ref::activity_digest, EventRef},
};
use mongodb::{
    options::{ClientOptions, Credential},
    Client,
};
use serde_json::json;
use std::{
    collections::BTreeSet,
    sync::{atomic::Ordering, Arc},
    time::{Duration, Instant},
};
use tokio::sync::mpsc;

struct Builder;
impl FrozenTurnBuilder for Builder {
    fn prepare<'a>(
        &'a self,
        plan: &'a AdmittedPlan,
        target: &'a StoredTarget,
        current: &'a ResolvedChannel,
    ) -> futures_util::future::BoxFuture<'a, Result<FrozenTurn, ExecutionError>> {
        let turn = crate::turns::routed::test_support::frozen(plan, target, current, 16);
        Box::pin(async move { Ok(turn) })
    }
}

pub(super) async fn exercise(
    uri: &str,
    db: &Database,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let name = db.name();
    super::super::super::migrate(db).await?;
    migrate(db).await?;
    db.run_command(super::super::super::role(name, false))
        .await?;
    db.run_command(doc! {
        "createRole": "cma_eg_shared_wildcard_runtime",
        "privileges": [{
            "resource": {"db": name, "collection": ""},
            "actions": ["find", "insert", "update", "remove", "listIndexes", "listCollections"]
        }],
        "roles": []
    })
    .await?;
    let password = uuid::Uuid::new_v4().to_string();
    db.run_command(doc! {"createUser":"shared-runtime","pwd":&password,"roles":[{"role":"cma_eg_shared_wildcard_runtime","db":name}]}).await?;
    db.run_command(doc! {"createUser":"isolated-runtime","pwd":&password,"roles":[{"role":"cma_eg_runtime","db":name}]}).await?;

    let connect = |username: &str| {
        let username = username.to_owned();
        let password = password.clone();
        async move {
            let mut options = ClientOptions::parse(uri).await?;
            options.credential = Some(
                Credential::builder()
                    .username(username)
                    .password(password)
                    .source(name.to_owned())
                    .build(),
            );
            Client::with_options(options)
        }
    };

    let shared_records = MongoRecords::open_with_authority(
        connect("shared-runtime").await?.database(name),
        SharedSchema,
    )
    .await?;
    let shared_client =
        RecordClient::new("https://records.example", "fixture")?.with_database(shared_records);
    assert_eq!(
        shared_client.whatsapp_flows_readiness().await,
        WhatsappFlowsReadiness::Ready
    );

    let keys = Arc::new(fixture::keys());
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let mut wa_source = source();
    if let Source::Whatsapp { forms_enabled, .. } = &mut wa_source {
        *forms_enabled = true;
    }
    let mut channel = fixture::request(
        |value| {
            value["routing"]["default_targets"] = json!(["default"]);
            value["sources"] = json!([wa_source]);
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
    current.pointer.record_url = shared_client
        .record_url(current.definition.record_id.as_str())?
        .to_string();
    current.id = current.pointer.seal_id(&keys)?;
    let routing = current.definition.routing.as_mut().unwrap();
    routing.default_consumer.non_human = Some(true);
    routing.default_consumer.reply.auto_final = Some(true);
    let blob = cmaeg_core::seal::seal_blob(
        &keys,
        &serde_json::to_vec(&channel.definition.to_blob_json())?,
    )?;
    shared_client
        .put(
            &channel.pointer.record_id,
            &channel.definition.owner.subject,
            &blob,
            None,
        )
        .await?;

    let shared_resolver = ChannelResolver::new(
        Arc::new(shared_client.clone()),
        keys.clone(),
        Default::default(),
    );
    let channel = shared_resolver.resolve_current(channel.id.as_str()).await?;
    let caller = AgentCaller {
        key_hash: *channel.consumer_key_hash(None).unwrap(),
    };
    let shared_plans = PlanStore::new(shared_client.clone(), keys.clone());

    let admit = |plans: PlanStore, wamid: &'static str| {
        let (channel, keys, wa_source) = (channel.clone(), keys.clone(), wa_source.clone());
        async move {
            let body = envelope(vec![text(wamid, "Hello")]);
            let verified = VerifiedWhatsappMessage {
                channel,
                source: wa_source.clone(),
                message: webhook::extract(&wa_source, &body).unwrap().remove(0),
                body,
                received: Instant::now(),
                received_at: now,
            };
            let mut req = whatsapp::launch(&verified, None, &keys, now).unwrap();
            req.activity.occurred_at = time::OffsetDateTime::from_unix_timestamp(now)
                .unwrap()
                .format(&time::format_description::well_known::Rfc3339)
                .unwrap();
            let mut ev = req.event_ref.open(&keys, now).unwrap().payload;
            ev.activity_sha256 = Some(activity_digest(&req.activity));
            req.event_ref = EventRef::seal(&ev, &keys).unwrap();
            req.idempotency_key = IdempotencyKey::from_event(&req.activity.event_id);
            let OrdinaryPlan::Routed(planned) = routing_plan::plan(
                &req,
                &keys,
                now,
                RoutingOptions {
                    enabled: true,
                    attributes_signed: true,
                    non_human_providers: &BTreeSet::from(["cma_codex".into()]),
                },
            )
            .unwrap() else {
                panic!("routed plan required");
            };
            let cand = Candidate::prepare(&req, &planned, wamid.as_bytes(), &keys, now)
                .unwrap()
                .with_received_at_ms(now.saturating_mul(1000))
                .unwrap();
            plans.admit(&cand).await.unwrap()
        }
    };

    let plan_ord = admit(shared_plans.clone(), "wamid.shared.ord").await;
    let plan_primary = admit(shared_plans.clone(), "wamid.shared.primary").await;

    // Seed retained legacy Bound form cards (no ReplyStore guard) before marker removal.
    let providers = Arc::new(ProviderClient::new(
        ProviderRegistry::parse("[]")?,
        Duration::from_secs(2),
        Duration::from_secs(2),
        2,
    )?);
    let shared_cards = Arc::new(InteractionStore::new(
        shared_client.clone(),
        keys.clone(),
        providers.clone(),
    ));
    let graph = Arc::new(Graph::default());
    let management = Arc::new(Management::new(
        compile::compile(&form_message()).unwrap().digest,
    ));
    let mut seed_forms = Forms::new(
        shared_client.clone(),
        keys.clone(),
        shared_resolver.clone(),
        shared_cards.as_ref().clone(),
        WhatsappClient::production()?.with_transport(graph.clone()),
        true,
        true,
    );
    seed_forms.provisioner.manager = management;
    for (plan, prep_key, commit_key) in [
        (&plan_ord, "prep-ord", "commit-ord"),
        (&plan_primary, "prep-primary", "commit-primary"),
    ] {
        let ev = FrozenTurn::event_ref(plan, &plan.targets[0], &keys)
            .unwrap()
            .open(&keys, now)?
            .payload;
        let prep = seed_forms
            .prepare(&channel, &ev, &form_message(), prep_key)
            .await
            .unwrap();
        let (card, _) = shared_cards
            .load_whatsapp_flow(&prep.preparation_id)
            .await
            .unwrap();
        let asset_id = &card.native_whatsapp_flow.as_ref().unwrap().asset_registry;
        for _ in 0..5 {
            seed_forms.provisioner.advance(asset_id).await.unwrap();
        }
        let FormPreparationState::Ready { preparation_ref } =
            seed_forms.status(&channel, &ev).await.unwrap().state
        else {
            panic!("form not ready");
        };
        seed_forms
            .commit(
                &channel,
                &ev,
                &form_message(),
                &preparation_ref,
                commit_key,
                tokio::time::Instant::now() + Duration::from_secs(8),
            )
            .await
            .unwrap();
    }
    assert_eq!(graph.calls.load(Ordering::SeqCst), 2);

    // Delete optional whatsapp_forms migration marker while retained Bound cards remain.
    db.collection::<Document>(MIGRATIONS)
        .delete_one(doc! {"_id": "whatsapp_forms"})
        .await?;

    let http = HttpServer::start().await;
    let run_compose = |client: RecordClient| {
        let (providers, keys) = (providers.clone(), keys.clone());
        async move {
            let mut cfg = routed_config();
            cfg.management.master_keys = keys.clone();
            let mut state = ManagementState::new(
                providers.clone(),
                Arc::new(client.clone()),
                Arc::new(CreatorAuthenticator::new("https://identity.example").unwrap()),
                cfg.management.clone(),
                cfg.channel_cache.clone(),
            );
            state.whatsapp_flows_readiness = state.records.whatsapp_flows_readiness().await;
            let cards = InteractionStore::new(client.clone(), keys.clone(), providers);
            let forms = Arc::new(Forms::new(
                client,
                keys,
                state.resolver.clone(),
                cards,
                WhatsappClient::production().unwrap(),
                false,
                false,
            ));
            let (sink, _rx) = ShardedScheduler::channel(4);
            let tracker = TurnTracker::new(state.readiness.clone());
            let comp = compose(
                &cfg,
                &mut state,
                Deps {
                    media: None,
                    tool_providers: Arc::new(Default::default()),
                    delivery: Arc::new(sink),
                    tracker,
                    custom: CustomDelivery::new(
                        cfg.management.public_url.clone(),
                        Arc::new(Default::default()),
                    ),
                    partitions: None,
                    whatsapp_forms: Some(forms),
                },
            )
            .await?;
            Ok::<_, Box<dyn std::error::Error + Send + Sync>>((state, comp))
        }
    };
    let make_exec = |plans: PlanStore, resolver: ChannelResolver, journal: Journal| {
        let (tx, rx) = mpsc::channel(4);
        let auth = Arc::new(resolver);
        let delivery = RoutedDelivery::new(
            plans.clone(),
            journal.clone(),
            auth.clone(),
            DeliveryCoordinator::new(Arc::new(ShardedScheduler::new(tx))),
        );
        let tools = delivery.tool_replies();
        let port = Arc::new(HttpExecutionPort::new(
            http.client(true, Duration::from_secs(5)),
            Arc::new(Builder),
            plans,
            journal,
            auth,
        ));
        let exec = RoutedTargetExecutor::new(
            port,
            delivery,
            TurnTracker::new(Readiness::initialized()),
            &DeliveryConfig::default(),
        );
        (exec, tools, rx)
    };

    // 1. Shared-schema wildcard account classifies missing marker as Unavailable (not Unprovisioned).
    let (shared_state, shared_comp) = run_compose(shared_client.clone()).await?;
    assert_eq!(
        shared_state.whatsapp_flows_readiness,
        WhatsappFlowsReadiness::Unavailable
    );
    assert!(!shared_state.whatsapp_flows_ready());
    let shared_journal = shared_comp.tool_replies.journal.clone();
    assert!(shared_journal.whatsapp_flow_cards.is_some());

    let set_frames = |middle: serde_json::Value| {
        http.memory.lock().unwrap().config.replay_frames = Some(vec![
            json!({"type":"response.created","sequence_number":0,"response":{"id":"resp_accepted","object":"response","status":"queued","conversation":{"id":"agt_native"},"metadata":{},"output":[]}}),
            middle,
            json!({"type":"response.completed","sequence_number":2,"response":{"id":"resp_accepted","object":"response","status":"completed","conversation":{"id":"agt_native"},"metadata":{},"output":[]}}),
        ]);
    };
    let work_for = |plan: &AdmittedPlan| WorkItem {
        admitted: None,
        identity: plan.identity.clone(),
        target_id: plan.targets[0].id.clone(),
    };

    // Ordinary replay suppressed with 0 sends.
    set_frames(
        json!({"type":"response.output_text.delta","sequence_number":1,"item_id":"m","delta":"auto final"}),
    );
    let work_ord = work_for(&plan_ord);
    let (mut exec_ord, _, mut rx_ord) = make_exec(
        shared_plans.clone(),
        shared_resolver.clone(),
        shared_journal.clone(),
    );
    run_suppressed(&mut exec_ord, &work_ord, &mut rx_ord).await;

    // Marked primary_v1 replay suppressed with 0 sends and durable NotDispatched refusal receipt.
    set_frames(
        json!({"type":"response.output_item.done","sequence_number":1,"output_index":0,"item":{"id":"shared_primary","type":"message","role":"assistant","cmaeg_delivery":"primary_v1","content":[{"type":"output_text","text":"primary answer"}]}}),
    );
    let mut primary_journal = shared_journal;
    primary_journal.accepted_answer_receipts = true;
    let work_primary = work_for(&plan_primary);
    let (mut exec_pri, tools_pri, mut rx_pri) =
        make_exec(shared_plans, shared_resolver, primary_journal);
    run_suppressed(&mut exec_pri, &work_primary, &mut rx_pri).await;
    assert_eq!(graph.calls.load(Ordering::SeqCst), 2);
    let receipt = tools_pri
        .accepted_answer_receipt(
            caller,
            &channel,
            AnswerReceiptLookup {
                channel_id: channel.id.clone(),
                binding_id: plan_primary.targets[0].launch.provider.binding_id.clone(),
                event_id: plan_primary.identity.event_id.clone(),
                response_id: "resp_accepted".into(),
                item_id: "shared_primary".into(),
            },
        )
        .await
        .unwrap()
        .unwrap();
    let rv = serde_json::to_value(&receipt.result)?;
    assert_eq!(rv["dispatch"], "not_dispatched");
    assert_eq!(rv["outcome"], "rejected");
    assert_eq!(rv["reason"], "refused_before_dispatch");
    drain_comp(shared_comp, shared_state.readiness.clone()).await;

    // 2. Contrasting genuinely Unprovisioned isolated account (no marker, no form/wildcard grants).
    let iso_records = MongoRecords::open(connect("isolated-runtime").await?.database(name)).await?;
    assert!(iso_records
        .for_kind(RecordKind::WhatsappFlow)
        .get("probe")
        .await
        .is_err());
    let iso_client =
        RecordClient::new("https://records.example", "fixture")?.with_database(iso_records);
    let (iso_state, iso_comp) = run_compose(iso_client.clone()).await?;
    assert_eq!(
        iso_state.whatsapp_flows_readiness,
        WhatsappFlowsReadiness::Unprovisioned
    );
    let iso_journal = iso_comp.tool_replies.journal.clone();
    assert!(iso_journal.whatsapp_flow_cards.is_none());

    set_frames(
        json!({"type":"response.output_text.delta","sequence_number":1,"item_id":"m","delta":"allowed auto"}),
    );
    let iso_plans = PlanStore::new(iso_client.clone(), keys.clone());
    let plan_iso = admit(iso_plans.clone(), "wamid.shared.iso").await;
    let iso_resolver = ChannelResolver::new(Arc::new(iso_client), keys, Default::default());
    let work_iso = work_for(&plan_iso);
    let (mut exec_iso, _, mut rx_iso) = make_exec(iso_plans, iso_resolver, iso_journal);
    exec_iso.frame_limit = 1;
    assert!(matches!(
        exec_iso.execute(&work_iso).await,
        Disposition::Retry(_)
    ));
    exec_iso.frame_limit = usize::MAX;
    let (disp, ()) = tokio::join!(exec_iso.execute(&work_iso), async {
        let reply = next_durable_reply(&mut rx_iso).await;
        let _permit = reply.gate.attempt().await.unwrap();
        assert!(reply.gate.commit());
        reply
            .receipt
            .send(confirmed_receipt("allowed-unprovisioned"))
            .unwrap();
    });
    assert!(matches!(disp, Disposition::Settled));
    drain_comp(iso_comp, iso_state.readiness.clone()).await;
    Ok(())
}

async fn run_suppressed(
    exec: &mut RoutedTargetExecutor,
    work: &WorkItem,
    rx: &mut mpsc::Receiver<crate::delivery::intents::DeliveryCommand>,
) {
    exec.frame_limit = 1;
    assert!(matches!(exec.execute(work).await, Disposition::Retry(_)));
    exec.frame_limit = usize::MAX;
    assert!(matches!(exec.execute(work).await, Disposition::Settled));
    assert!(rx.try_recv().is_err());
}

async fn drain_comp(comp: crate::serve_routed::Composition, readiness: Readiness) {
    for mut worker in start_workers(comp, readiness) {
        assert!(worker.drain(Instant::now() + Duration::from_secs(5)).await);
    }
}
