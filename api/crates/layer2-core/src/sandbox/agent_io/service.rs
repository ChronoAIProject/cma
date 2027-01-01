use crate::{AgentId, Caller};

impl crate::sandbox::AgentReadService {
    /// Replay the common public projection under the same lineage checks and
    /// log-integrity rules used for history. This never reads the live lane.
    pub async fn events(
        &self,
        caller: &Caller,
        id: &AgentId,
        after: u64,
        limit: u16,
    ) -> Result<Vec<super::AgentEvent>, crate::sandbox::AgentReadError> {
        Ok(self
            .log(caller, id, after, limit)
            .await?
            .into_iter()
            .filter_map(|entry| super::AgentEvent::try_from(entry).ok())
            .collect())
    }
}
