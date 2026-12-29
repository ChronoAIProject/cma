//! Reconcile durable Launch commands before admitting new work.
use crate::rules::same_command_fingerprint;

use super::{
    store_error, LaunchCreateResult, LaunchService, LaunchServiceError, PublicTriggerId, SubjectId,
};

impl LaunchService {
    // formal: blocked — Return a durable replay only when its fingerprint matches | async store | The owner and command lookup and exact error mapping cross an effect boundary | launch_service_cases::exact_replay_precedes_mutable_launch_dependencies
    pub(super) async fn replayed_command(
        &self,
        owner: &SubjectId,
        public_id: &PublicTriggerId,
        command_key_hash: &str,
        command_fingerprint: &str,
    ) -> Result<Option<LaunchCreateResult>, LaunchServiceError> {
        let Some(existing) = self
            .launches
            .launch_by_command(owner, public_id, command_key_hash)
            .await
            .map_err(store_error)?
        else {
            return Ok(None);
        };
        if !same_command_fingerprint(&existing.command_fingerprint, command_fingerprint) {
            return Err(LaunchServiceError::IdempotencyKeyReused);
        }
        Ok(Some(LaunchCreateResult {
            launch: existing,
            created: false,
        }))
    }
}
