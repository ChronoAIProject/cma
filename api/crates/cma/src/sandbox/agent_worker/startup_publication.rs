use std::future::Future;
use std::time::{Duration, SystemTime};

use layer2_core::sandbox::store::{AgentStartupClaim, SandboxStoreError};
use layer2_core::sandbox::{Agent, AgentStatus, FirstMessageRecord, Sandbox, SandboxStatus};
use layer2_core::seconds_from_rfc3339;

use super::AgentWorker;

const MAX_PUBLICATION_ATTEMPTS: usize = 8;

impl AgentWorker {
    /// Record the first confirmed Ready write. Replayed publication must not
    /// call this again.
    pub(in crate::sandbox::agent_worker) fn startup_ready_committed(
        &self,
        claim: &AgentStartupClaim,
        publication_started: tokio::time::Instant,
    ) {
        if claim.agent.ready_at.is_some() {
            return;
        }
        self.schedule_completion_event(
            claim.agent.clone(),
            "ordinary",
            super::create_completion::runtime_path(&claim.agent, &claim.sandbox),
            super::create_completion::CompletionTiming {
                admission_ms: None,
                admitted_desktop: None,
                admitted_machine_included: None,
                ready_at: SystemTime::now(),
                publish_ready_ms: publication_started.elapsed().as_millis() as u64,
                startup_phases: self.take_startup_timing(&claim.agent.id),
            },
        );
    }

    // Only durable publication belongs in this closure, never runtime side effects.
    pub(in crate::sandbox) async fn retry_startup_publication<F, Fut, T>(
        &self,
        mut agent: Agent,
        sandbox: &Sandbox,
        now: SystemTime,
        mut publish: F,
    ) -> Result<T, SandboxStoreError>
    where
        F: FnMut(Agent, SystemTime) -> Fut,
        Fut: Future<Output = Result<T, SandboxStoreError>>,
    {
        let started = tokio::time::Instant::now();
        for attempt in 0..MAX_PUBLICATION_ATTEMPTS {
            let at = now + started.elapsed();
            if !holds_startup_authority(&agent, &self.config.holder, at) {
                return Err(SandboxStoreError::Conflict);
            }
            // Do not embed the full commit future in the retry and open frames.
            // The same attempt stays inside its existing authority and task scope.
            match Box::pin(publish(agent.clone(), at)).await {
                Err(SandboxStoreError::Conflict) if attempt + 1 < MAX_PUBLICATION_ATTEMPTS => {
                    let current = self
                        .dependencies
                        .store
                        .get_agent(&agent.id)
                        .await?
                        .ok_or(SandboxStoreError::NotFound)?;
                    // An aborted ownership-fence write can leave the Agent
                    // completely unchanged. Retry only this durable publication;
                    // the closure must never repeat a native side effect.
                    if current != agent && !only_startup_metadata_changed(&agent, &current) {
                        return Err(SandboxStoreError::Conflict);
                    }
                    let parent = self
                        .dependencies
                        .store
                        .get_sandbox(&agent.sandbox_id)
                        .await?
                        .ok_or(SandboxStoreError::NotFound)?;
                    if parent.id != sandbox.id
                        || parent.owner != agent.owner
                        || parent.status != SandboxStatus::Active
                        || !parent.credential.delivered
                        || parent.lifecycle.checkpoint_capture.is_some()
                        || parent.runtime.is_none()
                        || parent.runtime != sandbox.runtime
                    {
                        return Err(SandboxStoreError::Conflict);
                    }
                    agent = current;
                }
                result => return result,
            }
        }
        Err(SandboxStoreError::Conflict)
    }
}

pub(super) fn holds_startup_authority(agent: &Agent, holder: &str, now: SystemTime) -> bool {
    agent.status == AgentStatus::Starting
        && agent.requested_stop_reason.is_none()
        && agent.deleted_at.is_none()
        && agent.work.lease.as_ref().is_some_and(|lease| {
            lease.holder == holder
                && lease.fence > 0
                && seconds_from_rfc3339(&lease.expires_at).is_some_and(|seconds| {
                    now < SystemTime::UNIX_EPOCH + Duration::from_secs(seconds)
                })
        })
}

pub(super) fn only_startup_metadata_changed(previous: &Agent, current: &Agent) -> bool {
    if current.revision <= previous.revision
        || current.conversation.last_seq < previous.conversation.last_seq
    {
        return false;
    }
    if previous.conversation.first_message != current.conversation.first_message {
        let Some(first) = current.conversation.first_message.as_ref() else {
            return false;
        };
        if previous.conversation.first_message.is_some()
            || FirstMessageRecord::new(&previous.creation_key, &first.text, &first.queued_at)
                .as_ref()
                != Ok(first)
        {
            return false;
        }
    }
    let mut normalized = current.clone();
    normalized.revision = previous.revision;
    normalized.updated_at = previous.updated_at.clone();
    normalized.title = previous.title.clone();
    normalized.conversation.last_seq = previous.conversation.last_seq;
    normalized.conversation.first_message = previous.conversation.first_message.clone();
    normalized == *previous
}
