use super::*;
use crate::first_message::rules::{first_message_refusal, FirstMessageRefusal};
use cma_usage::admission::AdmissionRefusal;

impl AgentOperationService {
    // formal: core — Keep the current worker and store the exact admitted budget or active-session refusal. | first_message::rules::first_message_refusal
    pub(super) async fn refuse_first_message_admission(
        &self,
        current: &Agent,
        authority: &AgentWorkAuthority,
        reason: AdmissionRefusal,
    ) -> Result<FirstMessageDispatchOutcome, AgentOperationError> {
        require_work_authority(current, authority)?;
        let at = now_rfc3339();
        let mut next = current.clone();
        let record = next
            .conversation
            .first_message
            .as_mut()
            .ok_or_else(|| AgentOperationError::Corrupt("first message disappeared".into()))?;
        match first_message_refusal(reason) {
            FirstMessageRefusal::Budget(reason) => record.refuse_budget(reason, at.clone()),
            FirstMessageRefusal::SessionCapacity => record.refuse_session_capacity(at.clone()),
            FirstMessageRefusal::Invalid => {
                return Err(AgentOperationError::Corrupt(
                    "invalid first message refusal".into(),
                ))
            }
        }
        .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?;
        let refused = record.clone();
        self.commit_change(current, next, vec![first_message_log(&refused)], at)
            .await?;
        Ok(FirstMessageDispatchOutcome::Accepted(refused))
    }
}
