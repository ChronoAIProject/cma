use super::*;
use crate::store::agent_failure_pacing::{
    ConnectionRetryAdmission, ConnectionRetryObservation, ConnectionRetryRefusal,
};
use layer2_core::sandbox::store::AgentConnectionRecoveryCandidate;

pub(super) const CLASS: &str = "agent_runtime_unavailable";
pub(super) const REFUSAL: ConnectionRetryRefusal = ConnectionRetryRefusal::RuntimeUnavailable;
pub(super) const FIELD: &str = "worker_failure_pacing_v1";
pub(super) const RETRY_FIELD: &str = "retained_connection_retry_v1";

pub(super) fn time(seconds: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH
        + Duration::from_secs(layer2_core::seconds_from_rfc3339(NOW).unwrap() + seconds)
}

pub(super) fn stamp(seconds: u64) -> String {
    layer2_core::rfc3339_at(time(seconds))
}

pub(super) fn scans() -> u64 {
    crate::store::agent_log_telemetry::snapshot(
        crate::store::agent_log_telemetry::ScanCaller::ConversationPublication,
        true,
    )[0]
}

pub(super) async fn connection_retry_admission(
    store: &MongoSandboxStore,
    id: &AgentId,
    seconds: u64,
) -> ConnectionRetryAdmission {
    let agent = store.get_agent(id).await.unwrap().unwrap();
    let candidate =
        AgentConnectionRecoveryCandidate::from_agent(&agent).expect("live connection candidate");
    store
        .admit_connection_retry(&candidate, time(seconds))
        .await
        .unwrap()
}

pub(super) async fn assert_held_prefix(
    store: &MongoSandboxStore,
    held: &Agent,
    fresh: &Agent,
    member: &str,
    seconds: u64,
) {
    let mut buckets = vec![
        layer2_core::sandbox_shard_id(held.sandbox_id.as_str()),
        layer2_core::sandbox_shard_id(fresh.sandbox_id.as_str()),
    ];
    buckets.sort_unstable();
    buckets.dedup();
    let scope = layer2_core::agent_ownership::WorkScope {
        member_instance_id: member,
        protocol: layer2_core::agent_ownership::PROTOCOL_VERSION,
        buckets: &buckets,
        placement_revision: 1,
    };
    let page = store
        .live_agent_connections_in(&scope, None, 1)
        .await
        .unwrap();
    assert_eq!(page.candidates.len(), 1);
    assert_eq!(page.candidates[0].id.agent_id, held.id);
    assert!(matches!(
        store
            .admit_connection_retry(&page.candidates[0].id, time(seconds))
            .await
            .unwrap(),
        ConnectionRetryAdmission::Held
    ));
    let after = page.next.expect("held prefix must retain the continuation");
    let next = store
        .live_agent_connections_in(&scope, Some(&after), 1)
        .await
        .unwrap();
    assert_eq!(next.candidates.len(), 1);
    assert_eq!(next.candidates[0].id.agent_id, fresh.id);
    assert!(matches!(
        store
            .admit_connection_retry(&next.candidates[0].id, time(seconds))
            .await
            .unwrap(),
        ConnectionRetryAdmission::Due(_)
    ));
}

pub(super) async fn observation(
    store: &MongoSandboxStore,
    id: &AgentId,
    seconds: u64,
) -> ConnectionRetryObservation {
    match connection_retry_admission(store, id, seconds).await {
        ConnectionRetryAdmission::Due(observed) => observed,
        _ => panic!("connection inspection must be due"),
    }
}

pub(super) async fn owned_observation(
    store: &MongoSandboxStore,
    authority: &Arc<Authority>,
    seconds: u64,
) -> ConnectionRetryObservation {
    authority
        .run(observation(store, &authority.token.agent_id, seconds))
        .await
        .unwrap()
}

pub(super) async fn record(
    store: &MongoSandboxStore,
    observed: &ConnectionRetryObservation,
    seconds: u64,
    refusal: ConnectionRetryRefusal,
) -> bool {
    store
        .record_connection_retry(observed, refusal, time(seconds), Duration::from_secs(30))
        .await
        .unwrap()
}

pub(super) async fn fail(
    store: &MongoSandboxStore,
    authority: &Arc<Authority>,
    seconds: u64,
    refusal: ConnectionRetryRefusal,
) -> ConnectionRetryObservation {
    let observed = owned_observation(store, authority, seconds).await;
    assert!(authority
        .run(record(store, &observed, seconds, refusal))
        .await
        .unwrap());
    observed
}

pub(super) async fn marker(store: &MongoSandboxStore, id: &AgentId) -> Document {
    store
        .agents
        .find_one(doc! {"_id": id.as_str()})
        .await
        .unwrap()
        .unwrap()
        .get_document(RETRY_FIELD)
        .unwrap()
        .clone()
}

pub(super) async fn until(store: &MongoSandboxStore, id: &AgentId) -> String {
    marker(store, id).await.get_str("until").unwrap().to_owned()
}
