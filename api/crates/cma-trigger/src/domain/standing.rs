use super::*;
use crate::rules::publisher_standing;
use std::sync::Arc;
impl TriggerService {
    pub fn with_account_standing(
        mut self: Arc<Self>,
        standing: Arc<dyn layer2_core::account_deletion::AccountStanding>,
    ) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("publisher standing is configured before sharing")
            .standing = standing;
        self
    }
    // formal: blocked — Read authoritative standing and preserve the exact refusal | async standing port | The result classification and messages are proved; the port read is an async effect | trigger_service_cases::standing_gate_denies_public_trigger_preview
    pub(super) async fn require_public_owner(
        &self,
        subject: &layer2_core::SubjectId,
    ) -> Result<(), TriggerServiceError> {
        publisher_standing(self.standing.erasing(subject).await)
            .map_err(|detail| TriggerServiceError::Unavailable(detail.into()))
    }
}
impl LaunchService {
    // formal: blocked — Read authoritative standing and preserve the exact refusal | async standing port | The result classification and messages are proved; the port read is an async effect | launch_service_cases::publisher_standing_denies_new_work_with_exact_refusal_and_preserves_replay
    pub(super) async fn require_public_owner(
        &self,
        subject: &layer2_core::SubjectId,
    ) -> Result<(), LaunchServiceError> {
        publisher_standing(self.standing.erasing(subject).await)
            .map_err(|detail| LaunchServiceError::Unavailable(detail.into()))
    }

    pub fn with_account_standing(
        mut self: Arc<Self>,
        standing: Arc<dyn layer2_core::account_deletion::AccountStanding>,
    ) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("launch standing is configured before sharing")
            .standing = standing;
        self
    }
}
