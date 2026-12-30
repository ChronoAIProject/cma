use super::*;
use crate::resource_access::{AccessDecision, ResourceLineage, ResourceOwner};

pub(super) fn consumed_cursor(
    authority: &InventoryAuthority,
    query: &AgentListQuery,
    scan: &PageRequest,
    captured: &PersonalAgentProvenanceScan,
) -> Result<Option<String>, ResourceAccessError> {
    let limit = usize::from(scan.limit);
    let count = captured.complete.len() + captured.omitted.len();
    if count > limit + 1 {
        return Err(ResourceAccessStoreError::Corrupt.into());
    }
    let mut ids = Vec::with_capacity(count);
    for row in &captured.complete {
        let agent = row
            .provenance
            .resource
            .lineage
            .agent
            .as_ref()
            .ok_or(ResourceAccessStoreError::Corrupt)?;
        ids.push(agent.id.as_str());
    }
    if !captured.omitted.is_empty()
        && !matches!(&authority.scope, Some(ResourceOwner::Person { .. }))
    {
        return Err(ResourceAccessStoreError::Corrupt.into());
    }
    let mut previous = scan.cursor.as_deref();
    for omission in &captured.omitted {
        let agent = &omission.agent;
        if agent.owner != authority.caller.subject
            || !query.matches(&agent.sandbox_id, &agent.workspace_id, agent.status)
            || previous.is_some_and(|id| id >= agent.id.as_str())
        {
            return Err(ResourceAccessStoreError::Corrupt.into());
        }
        AccessDecision::personal(&authority.caller, &agent.owner).require(READ_CAPABILITY)?;
        ResourceLineage::validate_agent_parent_records(
            agent,
            &omission.workspace,
            &omission.worktree,
        )
        .map_err(ResourceAccessStoreError::from)?;
        previous = Some(agent.id.as_str());
        ids.push(agent.id.as_str());
    }
    ids.sort_unstable();
    if ids.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(ResourceAccessStoreError::Corrupt.into());
    }
    Ok((count > limit).then(|| ids[limit - 1].to_owned()))
}

pub(super) fn filtered_page(
    rows: Vec<AgentProvenanceInventoryRow>,
    query: &AgentProvenanceInventoryQuery,
    last_consumed: Option<String>,
    limit: u16,
) -> Page<AgentProvenanceInventoryRow> {
    let mut matches: Vec<_> = rows
        .into_iter()
        .take_while(|row| {
            last_consumed
                .as_deref()
                .is_none_or(|id| row.agent_id.as_str() <= id)
        })
        .filter(|row| {
            query
                .task_status
                .is_none_or(|status| row.task_status == status)
                && query
                    .creation_origin
                    .is_none_or(|category| row.creation_origin == category)
                && query
                    .channel_active
                    .is_none_or(|active| row.channel_usage.active == active)
                && query
                    .channel_history
                    .is_none_or(|history| row.channel_usage.has_history == history)
        })
        .collect();
    let next = if matches.len() > usize::from(limit) {
        matches.truncate(usize::from(limit));
        matches.last().map(|row| row.agent_id.to_string())
    } else {
        last_consumed
    };
    Page {
        items: matches,
        next,
    }
}
