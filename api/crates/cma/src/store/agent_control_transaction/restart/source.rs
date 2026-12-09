use super::*;

impl MongoSandboxStore {
    pub(crate) async fn scoped_restart_source(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
    ) -> Result<AgentRestartSource, SandboxStoreError> {
        let row = self.agents.find_one(doc! {
            "_id": agent.id.as_str(),
            "owner": agent.owner.as_str(),
            "revision": signed(agent.revision, "Agent revision").map_err(SandboxStoreError::Corrupt)?,
            "status": "restarting",
            "op_lease": record_bson(lease).map_err(SandboxStoreError::Corrupt)?,
        }).projection(doc! {(ACTIVE_RESTART_FIELD): 1, (RESTART_PREDECESSOR_FIELD): 1})
          .read_concern(ReadConcern::majority()).await.map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
          .ok_or(SandboxStoreError::Conflict)?;
        let acceptance: AgentRestartAcceptance = mongodb::bson::deserialize_from_bson(
            row.get(ACTIVE_RESTART_FIELD)
                .ok_or(SandboxStoreError::Conflict)?
                .clone(),
        )
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        qualified_restart_source(&row, agent, lease, &acceptance)
            .cloned()
            .ok_or(SandboxStoreError::Conflict)
    }
}

pub(in crate::store) fn qualified_restart_source<'acceptance>(
    row: &mongodb::bson::Document,
    agent: &Agent,
    lease: &ActiveOpLease,
    acceptance: &'acceptance AgentRestartAcceptance,
) -> Option<&'acceptance AgentRestartSource> {
    let source = acceptance.source.as_ref()?;
    let stop = &source.stop;
    let originating_fence = lease.originating_fence();
    (agent.status == AgentStatus::Restarting
        && lease.op_kind == MajorOpKind::RestartAgent
        && lease.op_fence >= originating_fence
        && !acceptance.operation_id.is_empty()
        && acceptance.operation_id == lease.op_id
        && acceptance.agent_id == agent.id
        && acceptance.worktree_id == agent.worktree_id
        && acceptance.revision > 0
        && acceptance.revision <= agent.revision
        && acceptance.next_incarnation > 1
        && agent
            .conversation
            .runtime_generation
            .and_then(|generation| generation.checked_add(1))
            == Some(acceptance.next_incarnation)
        && !source.conversation_id.trim().is_empty()
        && agent.conversation.conversation_id.as_deref() == Some(source.conversation_id.as_str())
        && stop.agent_id == agent.id
        && stop.workspace_id == agent.workspace_id
        && stop.runtime.sandbox_id == agent.sandbox_id
        && source.qualified_runtime.as_ref().is_none_or(|runtime| {
            runtime.sandbox_id == stop.runtime.sandbox_id
                && runtime.home_identity == stop.runtime.home_identity
                && runtime.generation > stop.runtime.generation
                && !runtime.boot_id.is_empty()
                && runtime.boot_id != stop.runtime.boot_id
        })
        && !stop.operation_id.is_empty()
        && stop.operation_id == acceptance.predecessor_stop_operation
        && stop.originating_fence > 0
        && stop.originating_fence < originating_fence
        && matches_restart_predecessor(row, acceptance))
    .then_some(source)
}
