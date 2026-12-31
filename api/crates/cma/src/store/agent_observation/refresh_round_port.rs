use super::*;

impl MongoAgentObservation {
    // formal: no decision — Forward the original collection, member, protocol and deadline to the shared process-wide round allocator.
    pub(super) async fn allocate_refresh_round(
        &self,
        deadline: Instant,
    ) -> Result<Option<i64>, AgentReadError> {
        cma_core_store::agent_observation_refresh_round::allocate_refresh_round(
            &self.members,
            &self.coordinator.instance_id,
            i64::from(PROTOCOL_VERSION),
            deadline,
        )
        .await
    }
}
