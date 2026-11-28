use super::*;
use crate::store::{LifecycleRecord, RepositoryWait};
use layer1_public::rest::AgentLifecycleRepositoryRecovery;

fn conflict() -> AgentLifecycleProvisioningError {
    AgentLifecycleProvisioningError::Conflict(
        "Repository recovery changed. Read the current operation before continuing.".into(),
    )
}

impl InlineAgentLifecycle {
    fn authorize_repository_recovery(
        &self,
        caller: &Caller,
        record: &LifecycleRecord,
    ) -> Result<(), AgentLifecycleProvisioningError> {
        if !caller.authorization.allows(Capability::UseOwnSandboxes)
            || !caller.authorization.allows(Capability::CreateSandbox)
        {
            return Err(AgentLifecycleProvisioningError::Forbidden);
        }
        if self.repository_connection_recovery.get() != Some(&true)
            || self.managed_repository_preflight.get() != Some(&true)
            || self.tasks.is_closed()
            || layer1_public::rest::creation_outcomes::is_covered_key(&record.key)
                != record.creation_fence.is_some()
            || record
                .creation_fence
                .as_ref()
                .is_some_and(|fence| !self.operations.supports_creation(fence))
        {
            return Err(AgentLifecycleProvisioningError::Unavailable);
        }
        if record.input.request.machine_included {
            self.require_task_experience(caller, &record.input.request)?;
        }
        Ok(())
    }

    pub(super) fn repository_recovery_token(
        &self,
        caller: &Caller,
        record: &LifecycleRecord,
    ) -> Option<String> {
        self.authorize_repository_recovery(caller, record).ok()?;
        record.repository_wait_token()
    }

    pub(super) async fn recover_repository_connection(
        &self,
        caller: &Caller,
        context: &CallerContext,
        id: &str,
        selection: AgentLifecycleRepositoryRecovery,
    ) -> Result<AgentLifecycleOperationView, AgentLifecycleProvisioningError> {
        self.authority(caller, Some(context))?;
        if selection.connection_id.is_empty()
            || selection.connection_id.len() > 128
            || !selection
                .connection_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
            || selection.wait_token.len() != 64
            || !selection
                .wait_token
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit())
        {
            return Err(AgentLifecycleProvisioningError::Invalid(
                "Invalid GitHub connection or repository wait token.".into(),
            ));
        }
        let read = || async {
            self.operations
                .repository_wait(&caller.subject, id)
                .await
                .map_err(|_| AgentLifecycleProvisioningError::Unavailable)?
                .ok_or(AgentLifecycleProvisioningError::Forbidden)
        };
        let wait = read().await?;
        self.authorize_repository_recovery(caller, &wait.record)?;
        let selection_id = selection.connection_id.as_str();
        let current_selection = |wait: &RepositoryWait| {
            wait.record
                .repository_access_pin
                .as_ref()
                .is_some_and(|pin| pin.connection.selection.connection_id == selection_id)
                && wait.record.status != "waiting_for_connection"
        };
        if current_selection(&wait) {
            return self
                .read(caller, id)
                .await
                .map_err(|_| AgentLifecycleProvisioningError::Unavailable);
        }
        if wait.record.repository_wait_token().as_deref() != Some(selection.wait_token.as_str()) {
            return Err(conflict());
        }
        let started = std::time::Instant::now();
        let record = &wait.record;
        let repository = record
            .input
            .request
            .repository
            .as_ref()
            .ok_or_else(conflict)?;
        let (default, qualified) = self
            .managed_repository_runtime_images
            .get()
            .ok_or(AgentLifecycleProvisioningError::Unavailable)?;
        let image = record.input.resolved_image.as_ref().unwrap_or(default);
        if !qualified.contains(image) {
            return Err(AgentLifecycleProvisioningError::Conflict(
                "The original runtime does not support verified GitHub repository access.".into(),
            ));
        }
        let target = record
            .connection
            .as_ref()
            .ok_or_else(conflict)?
            .target
            .clone();
        let pin = self
            .verify_repository_pin(
                &caller.subject,
                repository,
                image,
                Some(selection_id),
                record.repository_commit.as_deref(),
            )
            .await
            .map_err(|(reason, repair)| {
                tracing::debug!(
                    ?reason,
                    elapsed_ms = started.elapsed().as_millis(),
                    "Repository recovery was refused"
                );
                AgentLifecycleProvisioningError::RepositoryAccessRequired {
                    connection_target: target,
                    reason,
                    repair: repair.map(Box::new),
                }
            })?;
        if pin.connection.selection.connection_id != selection_id
            || record
                .repository_commit
                .as_deref()
                .is_some_and(|commit| commit != pin.commit)
        {
            return Err(conflict());
        }
        match self
            .operations
            .resume_verified_repository(&wait, &pin)
            .await
        {
            Ok(Some(resumed)) => {
                tracing::debug!(
                    elapsed_ms = started.elapsed().as_millis(),
                    "Repository recovery was accepted"
                );
                self.spawn_worker(resumed.id.clone());
                Ok(resumed.view())
            }
            Ok(None) => {
                tracing::debug!(
                    elapsed_ms = started.elapsed().as_millis(),
                    "Repository recovery lost its waiting version"
                );
                if current_selection(&read().await?) {
                    self.read(caller, id)
                        .await
                        .map_err(|_| AgentLifecycleProvisioningError::Unavailable)
                } else {
                    Err(conflict())
                }
            }
            Err(_) => {
                // The write may already be durable. Discovery can resume it and
                // the caller can observe the original operation on uncertainty.
                Err(AgentLifecycleProvisioningError::Unavailable)
            }
        }
    }
}
