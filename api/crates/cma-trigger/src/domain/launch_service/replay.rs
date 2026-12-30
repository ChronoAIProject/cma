//! Reconcile durable Launch commands before admitting new work.
use crate::rules::launch_replay_created;

use super::{
    store_error, LaunchCreateResult, LaunchService, LaunchServiceError, PublicTriggerId, SubjectId,
};

impl LaunchService {
    // Open proof obligation — Return a durable replay only when its fingerprint matches. same_command_fingerprint is verified. The async LaunchStore::launch_by_command lookup and typed store_error mapping still need contracts for absence, conflict and exact replay result. Boundary: launch_service_cases::exact_replay_precedes_mutable_launch_dependencies.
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
        let created = launch_replay_created(
            &existing.command_fingerprint,
            command_fingerprint,
            LaunchServiceError::IdempotencyKeyReused,
        )?;
        Ok(Some(LaunchCreateResult {
            launch: existing,
            created,
        }))
    }
}
