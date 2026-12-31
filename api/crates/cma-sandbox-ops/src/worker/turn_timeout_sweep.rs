//! Settle retained Agent deadlines within the existing ownership window.
use std::time::Duration;

use layer2_core::{
    agent_ownership::OwnershipCoordinator,
    sandbox::{
        agent_io::AgentCommandStore,
        store::{AgentConversationStore, SandboxStoreError},
        turn_timeout::TurnTimeoutSettlement,
    },
    AgentId,
};

use crate::reconciliation_direct_attempt::direct_store_failure;

use super::turn_timeout_rules::{
    turn_timeout_attempt_outcome, turn_timeout_candidate, turn_timeout_overdue_ms,
    turn_timeout_page_complete,
};

/// One due Agent and the exact deadline returned by the indexed discovery page.
#[derive(Clone, Debug)]
pub struct Candidate {
    pub id: AgentId,
    pub deadline_at_ms: i64,
}

#[derive(Default)]
pub struct TurnTimeoutSweep {
    after: Option<Candidate>,
}

impl TurnTimeoutSweep {
    // formal: no decision — Borrow the last discovered cursor for the next index read.
    pub fn after(&self) -> Option<&Candidate> {
        self.after.as_ref()
    }

    // formal: blocked — Advance through the discovered page under the existing coordinator and timeout. | OwnershipCoordinator and tokio::time::timeout | turn_timeout_page_complete, turn_timeout_attempt_outcome, turn_timeout_overdue_ms | turn_timeout::sweep_retains_full_page_and_clears_short_page
    pub async fn run<S: AgentConversationStore + AgentCommandStore + ?Sized>(
        &mut self,
        store: &S,
        ownership: Option<&OwnershipCoordinator>,
        rows: Vec<Candidate>,
        limit: usize,
        now: i64,
    ) -> bool {
        let complete = turn_timeout_page_complete(rows.len(), limit);
        for row in rows {
            // Advance before retryable IO; an unavailable early row cannot
            // starve later obligations. The authoritative row is never removed.
            self.after = Some(row.clone());
            let operation = async {
                let Some(ownership) = ownership else {
                    return Err(SandboxStoreError::Unavailable(
                        "turn policy owner unavailable".into(),
                    ));
                };
                let Some(authority) = ownership.local(&row.id).await else {
                    outcome("owner_elsewhere");
                    return Ok(());
                };
                authority
                    .run(settle_candidate(store, &row))
                    .await
                    .map_err(|_| SandboxStoreError::Conflict)?
            };
            let completed = tokio::time::timeout(Duration::from_secs(2), operation)
                .await
                .ok()
                .map(|result| result.map_err(|error| direct_store_failure(&error)));
            if let Some(label) = turn_timeout_attempt_outcome(completed) {
                outcome(label);
            }
            metrics::histogram!("cma_turn_policy_overdue_seconds")
                .record(turn_timeout_overdue_ms(now, row.deadline_at_ms) as f64 / 1_000.0);
        }
        if complete {
            self.after = None;
        }
        complete
    }
}

// formal: blocked — Observe the snapshot and command, apply turn_timeout_candidate and await the original atomic settlement. | AgentConversationStore and AgentCommandStore | turn_timeout_candidate | turn_timeout::sweep_retains_full_page_and_clears_short_page
pub async fn settle_candidate<S: AgentConversationStore + AgentCommandStore + ?Sized>(
    store: &S,
    candidate: &Candidate,
) -> Result<(), SandboxStoreError> {
    let Some(snapshot) = store.agent_message_snapshot(&candidate.id).await? else {
        return Ok(());
    };
    let observed = snapshot
        .agent
        .conversation
        .turn_timeout
        .as_ref()
        .map(|policy| (policy, policy.is_armed(), policy.deadline_at_ms()));
    let policy = turn_timeout_candidate(observed, candidate.deadline_at_ms)
        .ok_or(SandboxStoreError::Conflict)?;
    let command = store
        .get_command(&policy.binding().command_id)
        .await
        .map_err(|_| SandboxStoreError::Unavailable("turn policy command unavailable".into()))?
        .ok_or(SandboxStoreError::Conflict)?;
    let revision = policy.revision();
    let proof =
        TurnTimeoutSettlement::prepare(snapshot, command, revision, layer2_core::now_rfc3339())
            .map_err(|_| SandboxStoreError::Conflict)?;
    store.commit_turn_timeout(&proof).await?;
    outcome("terminal_recorded");
    Ok(())
}

// formal: blocked — Record the selected outcome label in the metrics library. | metrics::counter | turn_timeout::sweep_retains_full_page_and_clears_short_page
fn outcome(value: &'static str) {
    metrics::counter!("cma_turn_policy_reconciliation_total", "outcome" => value).increment(1);
}
