use super::{AgentProvenanceSnapshot, Page, PageRequest, SandboxStoreError, MAX_PAGE_SIZE};
use crate::{
    sandbox::{channel_usage::*, same_agent_creation_provenance},
    AgentId,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentChannelUsageSnapshot {
    pub task_status: crate::sandbox::AgentTaskStatus,
    pub provenance: AgentProvenanceSnapshot,
    pub state: AgentChannelUsageState,
}

impl AgentChannelUsageSnapshot {
    pub fn validate(&self, id: &AgentId) -> Result<(), SandboxStoreError> {
        self.state.validate()?;
        if !same_agent_creation_provenance(
            &self.state.creation,
            &self.provenance.creation_provenance(id)?,
        ) {
            return Err(SandboxStoreError::Corrupt(
                "channel usage creation identity changed".into(),
            ));
        }
        Ok(())
    }
}

/// These internal facts are never authorization evidence. Management services
/// must authorize reads and revalidate the included resource fence immediately
/// before disclosure. Mutation callers additionally need current bridge/grant
/// authority; this port only provides the Agent-side durable transaction.
#[async_trait::async_trait]
pub trait AgentChannelUsageStore: Send + Sync {
    async fn agent_channel_usage_snapshot(
        &self,
        id: &AgentId,
    ) -> Result<AgentChannelUsageSnapshot, SandboxStoreError>;

    /// One bounded append and summary update. Exact retries replay their original
    /// event after checking the current resource fence. No Agent, origin, log,
    /// runtime attachment, ownership or grant is rewritten.
    async fn record_agent_channel_usage(
        &self,
        request: ChannelUsageMutation,
    ) -> Result<ChannelUsageEvent, SandboxStoreError>;

    /// Stable ascending revision cursor. Includes a current authorization fence;
    /// every emitted and hidden lookahead event must pass integrity validation.
    async fn agent_channel_usage_history(
        &self,
        id: &AgentId,
        page: &PageRequest,
    ) -> Result<(AgentChannelUsageSnapshot, Page<ChannelUsageEvent>), SandboxStoreError>;
}

// formal: core — Pass the request limit, shared maximum and exact optional cursor bytes. Map a refused page to InvalidPage. | sandbox::channel_usage::history_rules::channel_history_cursor
pub fn channel_usage_cursor(page: &PageRequest) -> Result<u64, SandboxStoreError> {
    history_rules::channel_history_cursor(
        page.limit,
        MAX_PAGE_SIZE,
        page.cursor.as_deref().map(str::as_bytes),
    )
    .ok_or(SandboxStoreError::InvalidPage)
}

pub fn channel_usage_page(
    snapshot: &AgentChannelUsageSnapshot,
    page: &PageRequest,
    preceding: Option<&ChannelUsageEvent>,
    mut events: Vec<ChannelUsageEvent>,
) -> Result<Page<ChannelUsageEvent>, SandboxStoreError> {
    let cursor = channel_usage_cursor(page)?;
    snapshot.validate(&snapshot.state.creation.agent_id)?;
    let corrupt = || SandboxStoreError::Corrupt("channel usage history is incomplete".into());
    let window = history_rules::channel_history_window(
        snapshot.state.revision,
        cursor,
        u32::from(page.limit),
    )
    .ok_or(SandboxStoreError::InvalidPage)?;
    let mut previous = if let Some(predecessor) = window.predecessor {
        let event = preceding.ok_or_else(corrupt)?;
        event.validate()?;
        if event.after.revision != predecessor
            || !same_agent_creation_provenance(&event.after.creation, &snapshot.state.creation)
        {
            return Err(corrupt());
        }
        event.after.clone()
    } else {
        AgentChannelUsageState::empty(snapshot.state.creation.clone())
    };
    if events.len() as u64 != window.expected {
        return Err(corrupt());
    }
    for event in &events {
        event.validate()?;
        if !event.before.same_retained_state(&previous) {
            return Err(corrupt());
        }
        previous = event.after.clone();
    }
    if previous.revision == snapshot.state.revision
        && !previous.same_retained_state(&snapshot.state)
    {
        return Err(corrupt());
    }
    let next = window
        .cursor_row
        .map(|index| events[index as usize].after.revision.to_string());
    events.truncate(window.limit as usize);
    Ok(Page {
        items: events,
        next,
    })
}
