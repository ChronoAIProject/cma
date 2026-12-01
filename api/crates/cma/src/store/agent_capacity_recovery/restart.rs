//! A discovered completed carrier is a routing candidate, never an IO grant.
use super::{discovery, receipts, records, transactions, RecoveryService};
use crate::store::transaction_terminal::GuardedTerminal as _;
use crate::store::{
    agent_log_integrity::TransactionLogError,
    agent_log_segments::{incarnation, read_format, transaction_scope::TransactionScope},
    agents::read_agent,
};
use layer2_core::{
    sandbox::{
        agent_capacity_recovery::{
            ports::RecoveryError,
            state::{RecoveryPhase, RecoveryRequest},
        },
        store::SandboxStoreError,
        Agent, AgentStatus,
    },
    AgentId,
};
use mongodb::bson::doc;

const CAPACITY_RECOVERY_KEY_PREFIX: &str = "capacity-recovery:";
const CAPACITY_RECOVERY_KEY_UPPER_BOUND: &str = "capacity-recovery;";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RestartDecision {
    /// Positively validated non-recovery Agent at this exact snapshot revision;
    /// the ordinary route still requires revision equality and performs its
    /// own intent, generation, fence and lease checks before scheduling.
    Ordinary {
        expected_revision: u64,
    },
    Completed(RecoveryRequest),
    /// Unsettled recovery work, a surviving capacity-recovery publication, or
    /// an ineligible segmented state does not prove that ordinary reconnection
    /// is safe. Later progress needs positive current evidence.
    Deferred,
}

fn ordinary_segmented_eligible(agent: &Agent) -> bool {
    matches!(
        agent.status,
        AgentStatus::Ready | AgentStatus::Working | AgentStatus::WaitingApproval
    ) && agent.failure.is_none()
}

impl RecoveryService {
    pub(crate) async fn restart_decision(
        &self,
        id: &AgentId,
    ) -> Result<RestartDecision, RecoveryError> {
        let mut session = self
            .store
            .client
            .start_session()
            .await
            .map_err(|_| RecoveryError::Unavailable)?;
        let mut scope = TransactionScope::start(&mut session)
            .await
            .map_err(|_| RecoveryError::Unavailable)?;
        let result: Result<RestartDecision, RecoveryError> = async {
            let row = scope
                .find_one(&self.store.agents, doc! {"_id": id.as_str()})
                .await
                .map_err(|error| transactions::error(TransactionLogError::Driver(error)))?
                .ok_or_else(|| transactions::error(SandboxStoreError::NotFound.into()))?;
            let agent = read_agent(&row).map_err(|error| transactions::error(error.into()))?;
            let format = read_format(&row).map_err(|error| transactions::error(error.into()))?;
            // Check recovery carriers across all formats and surviving
            // capacity-recovery publications in this exact snapshot.
            let has_recovery_work = scope
                .find_projected(
                    &records::collection(&self.store),
                    doc! {"agent_id": id.as_str()},
                    doc! {"_id": 1},
                )
                .await
                .map_err(|error| transactions::error(TransactionLogError::Driver(error)))?
                .is_some();
            let agent_incarnation = incarnation(&agent);
            let has_recovery_publication = scope
                .find_projected(
                    &self.store.segment_logs.publications,
                    doc! {
                        "agent_id": id.as_str(),
                        "incarnation": &agent_incarnation,
                        "publication_key": {
                            "$gte": CAPACITY_RECOVERY_KEY_PREFIX,
                            "$lt": CAPACITY_RECOVERY_KEY_UPPER_BOUND,
                        },
                    },
                    doc! {"_id": 1},
                )
                .await
                .map_err(|error| transactions::error(TransactionLogError::Driver(error)))?
                .is_some();
            if !has_recovery_work && !has_recovery_publication {
                return Ok(if format.is_none() || ordinary_segmented_eligible(&agent) {
                    RestartDecision::Ordinary {
                        expected_revision: agent.revision,
                    }
                } else {
                    RestartDecision::Deferred
                });
            }
            if format.is_none() {
                return Err(RecoveryError::InvalidEvidence);
            }
            if !has_recovery_work {
                return Ok(RestartDecision::Deferred);
            }
            // Discovery is capped at 32 requests/128KiB. Every candidate is
            // then re-read and bound to its immutable publication in this
            // snapshot while preserving InvalidEvidence vs Unavailable.
            let requests = discovery::for_agent(&self.store, id).await?;
            for request in requests {
                let Some(stored) = receipts::read(&self.store, &agent, &request, &mut scope)
                    .await
                    .map_err(transactions::error)?
                else {
                    return Ok(RestartDecision::Deferred);
                };
                if stored.work.phase == RecoveryPhase::Completed {
                    receipts::require_current_result(&self.store, &agent, &stored, &mut scope)
                        .await
                        .map_err(transactions::error)?;
                    return Ok(RestartDecision::Completed(request));
                }
            }
            Ok(RestartDecision::Deferred)
        }
        .await;
        let _ = scope.release().abort_guarded().await;
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capacity_recovery_key_range_bounds_prefix_exactly() {
        let prefix = CAPACITY_RECOVERY_KEY_PREFIX.as_bytes();
        let upper = CAPACITY_RECOVERY_KEY_UPPER_BOUND.as_bytes();
        assert_eq!(prefix.len(), upper.len());
        assert_eq!(&prefix[..prefix.len() - 1], &upper[..upper.len() - 1]);
        assert_eq!(prefix[prefix.len() - 1] + 1, upper[upper.len() - 1]);
        assert!("capacity-recovery:0" >= CAPACITY_RECOVERY_KEY_PREFIX);
        assert!("capacity-recovery:ffff:step:2" < CAPACITY_RECOVERY_KEY_UPPER_BOUND);
        assert!("capacity-recovery;" >= CAPACITY_RECOVERY_KEY_UPPER_BOUND);
    }
}
