use super::{ActiveOpLease, Agent, AgentId, AgentStatus, MajorOpKind, SandboxStoreError, State};

pub(in crate::sandbox::store::memory) fn get_agent(state: &State, id: &AgentId) -> Option<Agent> {
    let stored = state.domain.agents.get(id)?;
    let mut agent = stored.clone();
    if let Some(lease) = observed_lease(state, stored) {
        agent.hydrate_operation_lease(Some(lease.clone()));
    }
    Some(agent)
}

fn observed_lease<'a>(state: &'a State, agent: &Agent) -> Option<&'a ActiveOpLease> {
    if agent.status != AgentStatus::Starting
        || agent.requested_stop_reason.is_some()
        || agent.operation_lease().is_some()
    {
        return None;
    }
    let lease = state.agent_startup.get(&agent.id)?.lease.as_ref()?;
    (lease.op_kind == MajorOpKind::StartAgent && lease.op_fence >= agent.operation_fence())
        .then_some(lease)
}

pub(in crate::sandbox::store::memory) fn strip_observed_lease(
    state: &State,
    current: &Agent,
    next: &mut Agent,
) -> Result<(), SandboxStoreError> {
    let Some(lease) = next
        .operation_lease()
        .filter(|lease| lease.op_kind == MajorOpKind::StartAgent)
    else {
        return Ok(());
    };
    if current.operation_lease().is_some() || !state.agent_startup.contains_key(&current.id) {
        return Ok(());
    }
    if observed_lease(state, current) != Some(lease) {
        return Err(SandboxStoreError::Conflict);
    }
    // The numbered operation lives in the startup map. Strip the read
    // projection before storing the aggregate and preserve its fence history.
    next.hydrate_operation_lease(None);
    Ok(())
}
