//! Direct-target admission uses HTTP records without enabling replica mode.
#[path = "../fake_cma.rs"]
#[allow(dead_code)]
mod fake_cma;

use super::routed_harness::{compose_test_routed, RoutedTestDeps};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use cmaeg::{
    channels::resolver::ResolvedChannel,
    delivery::{custom::CustomDelivery, router::ShardedScheduler},
    http::readiness::Readiness,
    ingress::{
        launch::{LaunchOutcome, LaunchRequest, TurnLauncher},
        routing_store::EventIdentity,
    },
    providers::{ProviderClient, ProviderRegistry},
    records::RecordClient,
    turns::{
        routed::{Authority, ExecutionError},
        TurnTracker,
    },
};
use cmaeg_core::{
    activity::{Activity, ActivityKind, SourceKind},
    channel::{ChannelDefinition, Secret},
    ids::{ConversationId, IdempotencyKey},
    seal::{ChannelPointer, EventRef, EventRefPayload, MasterKeyRing, ReplyAddress},
};
use futures_util::future::BoxFuture;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

struct Revoked;
impl Authority for Revoked {
    fn current<'a>(
        &'a self,
        _: &'a EventIdentity,
    ) -> BoxFuture<'a, Result<Arc<ResolvedChannel>, ExecutionError>> {
        Box::pin(async { Err(ExecutionError::AuthorityChanged) })
    }
}

pub(super) fn request(keys: &MasterKeyRing, records: &RecordClient) -> LaunchRequest {
    let mut definition: ChannelDefinition = serde_json::from_str(include_str!(
        "../../../cmaeg-core/tests/fixtures/channel.json"
    ))
    .unwrap();
    definition.record_id =
        cmaeg_core::ids::RecordId::new(uuid::Uuid::new_v4().to_string()).unwrap();
    definition.profile_digest = definition.profile.digest();
    definition.secrets.provider_credential = Some(Secret::new("synthetic-provider"));
    let pointer = ChannelPointer {
        v: 1,
        record_id: definition.record_id.clone(),
        record_url: records
            .record_url(definition.record_id.as_str())
            .unwrap()
            .to_string(),
    };
    let channel = Arc::new(ResolvedChannel {
        id: pointer.seal_id(keys).unwrap(),
        pointer,
        definition,
        agent_key_hash: [0; 32],
        consumer_keys: vec![],
        loaded_at: Instant::now(),
        version: 1,
    });
    let mut activity: Activity = serde_json::from_str(include_str!(
        "../../../cmaeg-core/tests/fixtures/activity.json"
    ))
    .unwrap();
    activity.source = SourceKind::Custom;
    let partition = activity.partition_key(&channel.definition.partition);
    let conversation_id = ConversationId::derive(keys, &channel.id, 1, &partition);
    let event_ref = EventRef::seal(
        &EventRefPayload {
            telegram_admission: None,
            v: 1,
            activity_sha256: Some(cmaeg_core::seal::event_ref::activity_digest(&activity)),
            channel_id: channel.id.clone(),
            record_id: channel.pointer.record_id.clone(),
            event_id: activity.event_id.clone(),
            partition_key: partition,
            conversation_id: conversation_id.clone(),
            expires_at: time::OffsetDateTime::now_utc().unix_timestamp() + 1800,
            reply: ReplyAddress::None,
            consumer: None,
            lineage: None,
        },
        keys,
    )
    .unwrap();
    LaunchRequest {
        timing: None,
        consumer: None,
        trace: tracing::Span::none(),
        channel,
        idempotency_key: IdempotencyKey::from_event(&activity.event_id),
        activity,
        conversation_id,
        event_ref,
        received_at: Instant::now(),
    }
}

#[tokio::test]
async fn plain_http_store_admits_one_direct_target_and_rejects_tampering() {
    let backend = fake_cma::FakeCma::start(false).await;
    let records = RecordClient::new(&backend.base_url, "cma-service").unwrap();
    let keys = Arc::new(MasterKeyRing::parse(&format!("1:{}", STANDARD.encode([1; 32]))).unwrap());
    let request = request(&keys, &records);
    let identity = EventIdentity {
        owner: request.channel.definition.owner.subject.clone(),
        channel_id: request.channel.id.clone(),
        record_id: request.channel.pointer.record_id.clone(),
        event_id: request.activity.event_id.clone(),
    };
    let registry = ProviderRegistry::parse(r#"[{"slug":"cma_codex","base_url":"http://127.0.0.1:9","kind":"responses_http","paths":{"agent_card":"/card","binding":"/bindings/{binding_id}","conversation":"/bindings/{binding_id}/conversations/{conversation_id}","responses":"/responses","recovery":{"response":"/responses/{response_id}","events":"/responses/{response_id}/events"}},"max_inflight":1}]"#).unwrap();
    let (sender, _receiver) = tokio::sync::mpsc::channel(8);
    let harness = compose_test_routed(
        RoutedTestDeps {
            records,
            keys,
            providers: Arc::new(
                ProviderClient::new(registry, Duration::from_secs(1), Duration::from_secs(1), 1)
                    .unwrap(),
            ),
            authority: Arc::new(Revoked),
            delivery: Arc::new(ShardedScheduler::new(sender)),
            tracker: TurnTracker::new(Readiness::initialized()),
            custom: CustomDelivery::new("https://gateway.example".into(), Arc::default()),
        },
        Default::default(),
    );
    let mut tampered = request.clone();
    let ActivityKind::Message { text, .. } = &mut tampered.activity.kind else {
        panic!("message fixture");
    };
    text.push_str(" changed after sealing");
    assert!(matches!(
        harness.launch(tampered).await,
        LaunchOutcome::Refused(_)
    ));
    assert!(harness.plans.load(&identity).await.unwrap().is_none());
    let (first, duplicate) = tokio::join!(harness.launch(request.clone()), harness.launch(request));
    let (
        LaunchOutcome::Admitted {
            admission_id: first,
            ..
        },
        LaunchOutcome::Admitted {
            admission_id: duplicate,
            ..
        },
    ) = (first, duplicate)
    else {
        panic!("direct-target requests must acquire durable custody");
    };
    assert_eq!(first, duplicate);
    let plan = harness.plans.load(&identity).await.unwrap().unwrap();
    assert_eq!(plan.admission_id, first);
    assert_eq!(plan.targets.len(), 1);
    assert_eq!(harness.shutdown().await.aborted, 0);
}
