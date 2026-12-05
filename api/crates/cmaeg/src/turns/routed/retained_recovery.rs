use super::{
    dispatcher::{DispatchOutcome, Dispatcher},
    expiry::EXPIRED_BEFORE_START,
    journal, ExecutionError, Phase, TargetState,
};
use crate::ingress::routing_store::{AdmittedPlan, StoredTarget};
use moka::sync::Cache;
use std::time::Duration;
use tokio::time::Instant;

const RECHECK_INTERVAL: Duration = Duration::from_secs(300);

/// A bounded local delay. Durable state determines which actions are legal
/// after eviction, restart, or discovery by another process.
pub(super) struct RetainedRecovery(Cache<String, Instant>);

impl RetainedRecovery {
    pub(super) fn new() -> Self {
        Self(Cache::new(4096))
    }

    pub(super) fn is_deferred(&self, target: &str) -> bool {
        self.0
            .get(target)
            .is_some_and(|until| Instant::now() < until)
    }

    pub(super) fn defer(&self, target: &str) {
        self.0
            .insert(target.to_owned(), Instant::now() + RECHECK_INTERVAL);
    }
}

impl Dispatcher {
    pub(super) async fn retained_outcome(
        &self,
        plan: &AdmittedPlan,
        target: &StoredTarget,
        recovery: &RetainedRecovery,
    ) -> Result<Option<DispatchOutcome>, ExecutionError> {
        let journal = self.journal();
        let now = (journal.clock)();
        if target.launch.event.expires_at > now {
            return Ok(None);
        }
        let Some((state, _)) = journal.read::<TargetState>(&target.id).await? else {
            return Ok(None);
        };
        journal::validate(&state, plan, target)?;
        match state.phase {
            Phase::Starting | Phase::Unknown => {
                // Preserve ambiguous evidence after the original event loses
                // its authority to retry the provider start.
                // A live lease can still record a response to a POST made
                // before expiry. Keep discovering that response promptly.
                if state.ownership.until <= now {
                    recovery.defer(&target.id);
                }
                Ok(Some(DispatchOutcome::Unknown))
            }
            Phase::Completed { .. } | Phase::Refused { .. } => {
                if matches!(state.phase, Phase::Completed { .. }) {
                    journal
                        .project_execution_state(
                            &plan.identity,
                            target.launch.consumer.as_str(),
                            &state,
                        )
                        .await?;
                }
                if let Phase::Refused { code } = &state.phase {
                    if code != EXPIRED_BEFORE_START {
                        self.observe_refusal(plan, target, code).await;
                    }
                }
                Ok(Some(DispatchOutcome::Terminal(state.phase)))
            }
            Phase::Accepted { .. } => {
                // Replay can outlive the original event. Check for a current
                // denial before acquiring a lease for the accepted response.
                match self.current(plan, target).await {
                    Err(ExecutionError::AuthorityChanged) => {
                        recovery.defer(&target.id);
                        Err(ExecutionError::AuthorityChanged)
                    }
                    Err(error) => Err(error),
                    Ok(_) => Ok(None),
                }
            }
            Phase::Pending | Phase::Prepared => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn deferred_target_is_eligible_at_recheck() {
        let recovery = RetainedRecovery::new();
        recovery.defer("historical");
        assert!(recovery.is_deferred("historical"));
        assert!(!recovery.is_deferred("other"));
        tokio::time::advance(RECHECK_INTERVAL).await;
        assert!(!recovery.is_deferred("historical"));
    }
}
