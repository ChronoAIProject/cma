use super::*;
use crate::store::{
    agent_observation::MongoAgentObservation, agent_ownership::MongoAgentOwnership,
};
use cma_conversation_service::agent_observation::{observation_scope, AgentObservationService};
use layer2_core::{
    agent_ownership::{Member, OwnershipCoordinator, HEARTBEAT_INTERVAL_MS, PROTOCOL_VERSION},
};

pub(super) async fn observe(
    reads: Arc<AgentReadService>,
    store: &Arc<MongoSandboxStore>,
    serving: &mut tokio::task::JoinSet<()>,
    client: &Client,
    database: &str,
) -> (Arc<AgentReadService>, Arc<MongoAgentObservation>) {
    let native = Arc::new(MongoAgentOwnership::open(client, database).await.unwrap());
    let coordinator = OwnershipCoordinator::register(
        native,
        Member {
            instance_id: "capture-observer".into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://127.0.0.1:1".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 256,
        },
    )
    .await
    .unwrap();
    let heartbeating = coordinator.clone();
    serving.spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(HEARTBEAT_INTERVAL_MS)).await;
            heartbeating.maintain().await.unwrap();
        }
    });
    let observation = MongoAgentObservation::open(
        Arc::new((**store).clone().with_access_snapshot_session(true)),
        coordinator,
    )
    .await
    .unwrap();
    let service = AgentObservationService::new(reads.clone(), observation.clone());
    (reads.with_observation(service), observation)
}

pub(super) async fn route<T>(
    observer: Option<&Arc<MongoAgentObservation>>,
    agent: &Agent,
    response: impl std::future::Future<Output = T>,
) -> T {
    match observer {
        Some(observer) => {
            // Each HTTP request is routed with its own current read authority.
            let destination = observer
                .destination(&agent.id, &agent.created_at)
                .await
                .unwrap();
            observation_scope(destination.authority, response).await
        }
        None => response.await,
    }
}

#[tokio::test]
#[ignore = "requires a disposable Mongo replica set"]
async fn shared_indexed_capture_advance_preserves_the_original_post_after_opening_frames() {
    tokio::time::timeout(
        Duration::from_secs(25),
        exercise(TurnStopReason::EndTurn, true, true),
    )
    .await
    .unwrap();
}
