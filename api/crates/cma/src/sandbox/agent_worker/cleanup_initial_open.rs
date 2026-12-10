use std::time::{Duration, SystemTime};

use layer2_core::rfc3339_at;
use layer2_core::sandbox::store::{
    AgentWorkMutation, AgentWorkPublication, AgentWorkPublicationParents, SandboxStoreError,
};
use layer2_core::sandbox::{Agent, AgentLogKind, AgentWorkStep};
use layer3_adapter::wire::{AgentProcessCloseProof, FencedRequest};

use super::super::startup_support::initial_open_request;
use super::AgentWorker;
use crate::sandbox::native_retirement_finalizer::NativeRetirementFinalizer;
use crate::store::native_retirement_action::RetirementRecords;

impl AgentWorker {
    pub(super) async fn try_close_initial_open(
        &self,
        agent: &Agent,
        fence: u64,
        now: SystemTime,
    ) -> Result<bool, SandboxStoreError> {
        let Some(deadline) = agent.work.cleanup_not_before.as_deref() else {
            return Ok(false);
        };
        let Some(debt) = agent.initial_open_lease_debt() else {
            return Ok(false);
        };
        if deadline <= rfc3339_at(now).as_str() {
            return Ok(false);
        }

        let started = tokio::time::Instant::now();
        // Keep the bounded attempt inside the FenceInteraction lease. A timeout
        // leaves the existing Close schedule and the same idempotent request.
        let proof = tokio::time::timeout(Duration::from_secs(8), async {
            let delivery = self.config.capture_delivery.as_ref()?;
            let native = self.dependencies.adapter.runtime_recovery()?;
            let sandbox = self
                .dependencies
                .store
                .get_sandbox(&agent.sandbox_id)
                .await
                .ok()??;
            if !NativeRetirementFinalizer::applies(&sandbox)
                || delivery.store.action(&sandbox.id).await.ok()?.is_some()
            {
                return None;
            }
            let context = self.context_with_parent(agent, Some(sandbox)).await.ok()?;
            let open = initial_open_request(agent, &context);
            if open.operation_id != debt.operation_id || open.request_sha256 != debt.request_sha256
            {
                return None;
            }
            let bound = context.sandbox.runtime.as_ref()?;
            let status = self
                .dependencies
                .adapter
                .runtime_status(&context.runtime)
                .await
                .ok()?;
            if bound.boot_id.as_ref() != Some(&status.boot_id)
                || context.sandbox.runtime_process_matches(&status).ok() != Some(true)
                || delivery
                    .store
                    .action(&context.sandbox.id)
                    .await
                    .ok()?
                    .is_some()
            {
                return None;
            }
            let request = FencedRequest::new(
                fence,
                AgentProcessCloseProof {
                    runtime: status.ready_process_identity().ok()?,
                    close: agent.close_process_request().ok()?,
                    open_request_sha256: open.request_sha256,
                    worktree_path: context.worktree.path.clone(),
                },
            );
            let close = || native.close_confirmed_agent_open(&context.runtime, &request);
            match tokio::time::timeout(Duration::from_secs(3), close()).await {
                Ok(Ok(())) => {}
                Ok(Err(layer3_adapter::AdapterError::Unavailable(_))) | Err(_) => {
                    close().await.ok()?;
                }
                Ok(Err(_)) => return None,
            }

            Some(context.publication_parents())
        })
        .await;
        let Ok(Some(parents)) = proof else {
            return Ok(false);
        };
        self.publish_initial_open_close(agent, fence, now + started.elapsed(), parents)
            .await?;
        Ok(true)
    }

    async fn publish_initial_open_close(
        &self,
        current: &Agent,
        fence: u64,
        now: SystemTime,
        parents: AgentWorkPublicationParents,
    ) -> Result<(), SandboxStoreError> {
        let stamp = rfc3339_at(now);
        let mut agent = current.clone();
        agent
            .complete_confirmed_initial_open_close(&self.config.holder, fence, stamp.clone())
            .map_err(|_| SandboxStoreError::Conflict)?;
        let mutation = AgentWorkMutation {
            expected_agent_revision: current.revision,
            holder: self.config.holder.clone(),
            fence,
            agent,
            worktree: None,
            appended_at: stamp,
            sandbox_event: None,
            agent_logs: vec![
                AgentLogKind::WorkStepCompleted {
                    step: AgentWorkStep::FenceInteraction,
                },
                AgentLogKind::WorkStepCompleted {
                    step: AgentWorkStep::CloseProcess,
                },
            ],
        };
        match self
            .dependencies
            .store
            .try_publish_agent_work(mutation, parents)
            .await?
        {
            AgentWorkPublication::Published => Ok(()),
            AgentWorkPublication::KnownAborted => Err(SandboxStoreError::Conflict),
        }
    }
}
