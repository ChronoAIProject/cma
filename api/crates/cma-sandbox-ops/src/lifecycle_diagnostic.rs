//! Public reporting of exact pre-readiness Agent failure evidence.
use crate::lifecycle_diagnostic_rules::{
    lifecycle_diagnostic_fresh, lifecycle_preparation_category, lifecycle_startup_diagnostic,
};
use layer2_core::sandbox::{Agent, AgentLogEntry, AgentLogKind, AgentStatus};

// formal: blocked — Layer 2 Agent/log types, RFC3339 parse and String formatting project into the proved identity, recency and public classification rules | lifecycle_diagnostic::lifecycle_preparation_category_rule
pub fn preparation_diagnostic(
    agent: &Agent,
    entry: &AgentLogEntry,
    operation_updated_ms: i64,
) -> Option<String> {
    let failure = agent.failure.as_ref()?;
    let occurred = layer2_core::seconds_from_rfc3339(&entry.appended_at)?;
    if !lifecycle_diagnostic_fresh(
        agent.status == AgentStatus::Failed && agent.ready_at.is_none(),
        agent.id == entry.agent_id,
        agent.conversation.last_seq,
        entry.seq,
        agent.updated_at == entry.appended_at,
        occurred,
        operation_updated_ms,
    ) {
        return None;
    }
    if let Some((stage, recorded_failure)) = entry.kind.initial_preparation_failure() {
        let category = lifecycle_preparation_category(failure == recorded_failure, &failure.class)?;
        return Some(format!(
            "{category}: Agent preparation failed while {}.",
            stage.action()
        ));
    }
    lifecycle_startup_diagnostic(
        matches!(
            entry.kind,
            AgentLogKind::StatusChanged {
                from: AgentStatus::Starting,
                to: AgentStatus::Failed,
            }
        ),
        &failure.class,
    )
    .map(str::to_owned)
}
