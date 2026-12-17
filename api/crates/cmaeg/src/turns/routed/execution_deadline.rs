//! A turn's ingress deadline survives provider retries and replay owners.
use super::{admission_error, DispatchOutcome, Dispatcher, RunResult};
use crate::{
    activity::{Change, ConsumerState},
    ingress::routing_store::{AdmittedPlan, EventIdentity, StoredTarget},
    turns::routed::{
        tool_reply_store::ReplyStore, ExecutionError, Journal, Lease, Phase, TargetState,
        ToolReplyStatus,
    },
};
use std::time::Duration;
use tokio::time::Instant;

impl Journal {
    pub(in crate::turns::routed) fn execution_deadline(
        &self,
        lease: &Lease,
    ) -> Result<Instant, ExecutionError> {
        let deadline = lease.state.deadline_ms.ok_or(ExecutionError::Corrupt)?;
        let remaining = deadline.saturating_sub((self.clock_ms)()).max(0) as u64;
        Instant::now()
            .checked_add(Duration::from_millis(remaining))
            .ok_or(ExecutionError::Corrupt)
    }

    pub(in crate::turns::routed) async fn require_turn_running(
        &self,
        plan: &AdmittedPlan,
        target: &StoredTarget,
    ) -> Result<(), ExecutionError> {
        let (state, _) = self
            .read::<TargetState>(&target.id)
            .await?
            .ok_or(ExecutionError::Invalid)?;
        crate::turns::routed::journal::validate(&state, plan, target)?;
        if state.timed_out {
            Err(ExecutionError::Expired)
        } else {
            Ok(())
        }
    }

    async fn mark_timed_out(&self, lease: &mut Lease) -> Result<(), ExecutionError> {
        self.guard(lease).await?;
        if !lease.state.timed_out {
            let mut next = lease.state.clone();
            next.timed_out = true;
            self.commit(lease, next).await?;
        }
        Ok(())
    }
}

impl Dispatcher {
    pub(super) async fn run_before_deadline(
        &self,
        plan: &AdmittedPlan,
        target: &StoredTarget,
        lease: &mut Lease,
        ticket: &mut cmaeg_execution::turns::sequencer::Ticket,
    ) -> Result<RunResult, ExecutionError> {
        let mut active_scope = None;
        if lease.state.phase.terminal()
            || (matches!(lease.state.phase, Phase::Pending | Phase::Prepared)
                && lease.state.event_expires_at <= (self.journal.clock)())
        {
            return self
                .run(plan, target, lease, &mut active_scope, ticket)
                .await;
        }
        if lease.state.timed_out {
            ticket.release();
            return self
                .execution_timeout(plan, target, lease)
                .await
                .map(RunResult::Done);
        }
        let deadline = self.journal.execution_deadline(lease)?;
        if deadline > Instant::now() {
            if let Ok(result) = tokio::time::timeout_at(
                deadline,
                self.run(plan, target, lease, &mut active_scope, ticket),
            )
            .await
            {
                return result;
            }
        }
        if let Some(scope) = active_scope {
            *lease = scope.execution();
        }
        ticket.release();
        self.execution_timeout(plan, target, lease)
            .await
            .map(RunResult::Done)
    }

    pub(in crate::turns::routed) async fn timeout_replay(
        &self,
        identity: &EventIdentity,
        target_id: &str,
        lease: &mut Lease,
    ) -> Result<DispatchOutcome, ExecutionError> {
        let plan = self
            .plans
            .load(identity)
            .await
            .map_err(admission_error)?
            .ok_or(ExecutionError::Invalid)?;
        let target = plan
            .targets
            .iter()
            .find(|target| target.id == target_id)
            .ok_or(ExecutionError::Invalid)?;
        self.execution_timeout(&plan, target, lease).await
    }

    async fn execution_timeout(
        &self,
        plan: &AdmittedPlan,
        target: &StoredTarget,
        lease: &mut Lease,
    ) -> Result<DispatchOutcome, ExecutionError> {
        match lease.state.phase.clone() {
            phase @ Phase::Completed { .. } => return Ok(DispatchOutcome::Terminal(phase)),
            Phase::Refused { code } => {
                self.deliver_terminal_notice(plan, target, lease, &code)
                    .await?;
                return Ok(DispatchOutcome::Terminal(Phase::Refused { code }));
            }
            _ => {}
        }
        // A cancelled CAS or a successor may have changed ownership. The guard
        // must succeed before recording a timeout or authorizing a failure send.
        self.journal.mark_timed_out(lease).await?;
        let ambiguous = matches!(lease.state.phase, Phase::Starting | Phase::Unknown);
        let response_id = match &lease.state.phase {
            Phase::Accepted { response_id, .. } => Some(response_id.clone()),
            _ => None,
        };
        let mut change = Change::state(
            target.launch.consumer.as_str(),
            if ambiguous {
                ConsumerState::Unknown
            } else {
                ConsumerState::Failed
            },
            response_id,
        );
        if !ambiguous {
            change.refusal_code = Some("turn_timeout".into());
            change.processing_completed = true;
        }
        self.journal.observe(&plan.identity, change).await;
        if !ambiguous && !lease.state.timeout_settled {
            self.deliver_terminal_notice(plan, target, lease, "turn_timeout")
                .await?;
            if lease
                .state
                .delivery
                .as_ref()
                .is_some_and(|checkpoint| !checkpoint.status.settled())
            {
                return Ok(DispatchOutcome::TimedOut);
            }
            let store = ReplyStore(self.journal.clone(), lease.partition.clone());
            match store.close(plan, target).await? {
                ToolReplyStatus::Pending => return Err(ExecutionError::Busy),
                ToolReplyStatus::Unknown => return Ok(DispatchOutcome::TimedOut),
                ToolReplyStatus::None | ToolReplyStatus::Confirmed => {}
            }
            self.journal.guard(lease).await?;
            let mut next = lease.state.clone();
            next.timeout_settled = true;
            self.journal.commit(lease, next).await?;
        }
        Ok(DispatchOutcome::TimedOut)
    }
}

#[cfg(test)]
#[path = "execution_deadline_tests.rs"]
mod tests;
