use cma_conversation_domain::agent_log_event::{AgentLogEvent, AgentLogRecord};
use cma_types::AgentId;

/// A committed log entry with only the facts that conversation rules read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub agent: AgentId,
    pub sequence: u64,
    pub at: String,
    pub event: AgentLogEvent<'static>,
}

pub fn entry(sequence: u64, event: AgentLogEvent<'static>) -> Entry {
    Entry {
        agent: AgentId("agt_log".into()),
        sequence,
        at: format!("2026-12-31T00:00:{sequence:02}Z"),
        event,
    }
}

impl AgentLogRecord for Entry {
    fn agent_id(&self) -> &AgentId {
        &self.agent
    }

    fn sequence(&self) -> u64 {
        self.sequence
    }

    fn appended_at(&self) -> &str {
        &self.at
    }

    fn event(&self) -> AgentLogEvent<'_> {
        self.event
    }
}
