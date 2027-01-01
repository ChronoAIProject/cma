use super::event_rules::{
    already_published, approval_event, history_follows, observed_wait, ApprovalView,
};
use super::*;
use crate::agent_log_records::AgentLogKind;
use crate::turn_timeout::state::approval_awaited;
use crate::turn_timeout::TurnTimeout;

impl TurnTimeout {
    /// Public revisions order committed CMA observations. Provider revisions
    /// remain independently checked by the private receipt reducer.
    // formal: core — Check both states and their order, then publish every view that the earlier state did not have. | turn_timeout::approval::event_rules::already_published
    pub fn approval_events_since(
        &self,
        previous: &Self,
    ) -> Result<Vec<AgentLogKind>, TurnTimeoutError> {
        self.validate()?;
        previous.validate()?;
        self.require_history(previous)?;
        let before = views(previous)?;
        let mut events = Vec::new();
        for view in views(self)? {
            if already_published(&before, &view) {
                continue;
            }
            let waiting_since = timestamp(view.wait.start_ms)?;
            let deadline_at = timestamp(view.wait.deadline_ms)?;
            events.push(approval_event(
                view,
                self.binding.turn_sequence,
                self.revision,
                waiting_since,
                deadline_at,
            ));
        }
        Ok(events)
    }

    // formal: core — Compare the turn, action, state and revisions of both states. | turn_timeout::approval::event_rules::history_follows
    fn require_history(&self, previous: &Self) -> Result<(), TurnTimeoutError> {
        if !history_follows(
            self.binding == previous.binding,
            self.action_id == previous.action_id,
            self == previous,
            self.revision,
            previous.revision,
        ) {
            return Err(TurnTimeoutError::Conflict);
        }
        Ok(())
    }

    // formal: core — Give the disposition and the open wait of the budget to the rule. | turn_timeout::state::approval_awaited
    pub fn is_waiting_for_external_approval(&self) -> bool {
        let open_wait = self.approval.as_ref().map(ApprovalBudget::is_waiting);
        approval_awaited(self.disposition, open_wait)
    }
}

// formal: core — Name each visible wait by the digest of its turn and operation, in the stored order. | turn_timeout::approval::event_rules::observed_wait
fn views(policy: &TurnTimeout) -> Result<Vec<ApprovalView>, TurnTimeoutError> {
    let Some(budget) = &policy.approval else {
        return Ok(Vec::new());
    };
    let exhausted = budget.budget_exhaustion_at();
    let mut views = Vec::new();
    for operation in &budget.operations {
        let Some(wait) = observed_wait(
            operation,
            policy.disposition,
            policy.cause,
            budget.limits.episode_ms,
            exhausted,
        ) else {
            continue;
        };
        let id = fingerprint(&(&policy.binding, &operation.binding))?;
        views.push(ApprovalView {
            id: format!("external_{id}"),
            provider: operation.binding.provider.clone(),
            wait,
        });
    }
    Ok(views)
}

// formal: blocked — Write a time in UTC with milliseconds. | time | The formatter takes no decision and refuses a time outside its range. | turn_timeout::public_wait_times_keep_canonical_milliseconds
fn timestamp(ms: i64) -> Result<String, TurnTimeoutError> {
    let format = time::format_description::parse_borrowed::<2>(
        "[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:3]Z",
    )
    .map_err(|_| TurnTimeoutError::Invalid)?;
    time::OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000)
        .map_err(|_| TurnTimeoutError::Invalid)?
        .format(&format)
        .map_err(|_| TurnTimeoutError::Invalid)
}

#[cfg(test)]
mod tests;
