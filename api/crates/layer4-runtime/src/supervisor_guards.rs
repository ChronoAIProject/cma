use std::{future::Future, path::Path, pin::Pin};

use layer3_adapter::wire::v4::{
    RotateCredentialPayload, RotateCredentialReceipt, RuntimeIdentity, WorktreeTarget,
};
use serde::{de::DeserializeOwned, Serialize};

use super::{Phase, Supervisor};
use crate::failure::{Result, RuntimeError};
use crate::manager_ownership::OwnerSession;
use crate::mutation_ledger::{Fenced, Mutation, MutationEntry, MutationOutcome, MutationPermit};
use crate::mutation_store::ProcessFilter;
use crate::paths::safe_component;

impl Supervisor {
    pub(super) async fn authorize_workspace_recovery(
        &self,
        frame: &layer3_adapter::WorkspacePrepareRecoveryFrame,
    ) -> Result<()> {
        frame.validate().map_err(|error| {
            RuntimeError::rejected("workspace_recovery_authority", error.to_string())
        })?;
        self.require_credentialed().await?;
        let current = self.runtime_status(frame.runtime_request()).await?;
        if !layer3_adapter::same_runtime_writer(&current, &frame.runtime)
            || self.config.home_identity.is_none()
            || !self.agents.read().await.is_empty()
            || self.mutations.active(ProcessFilter::Any).await?
        {
            return Err(RuntimeError::rejected("workspace_recovery_authority", "Workspace recovery requires the exact current runtime and an empty live and durable Agent inventory"));
        }
        self.writer_boundary.require_no_writers().map_err(|error| {
            RuntimeError::unavailable("workspace_recovery_writer_present", error)
        })?;
        Ok(())
    }

    /// Public preparation may run after installation without any user credential.
    pub(super) async fn require_preparation(&self) -> Result<()> {
        if self.allow_unowned_preparation && *self.phase.read().await == Phase::Installed {
            Ok(())
        } else {
            self.require_credentialed().await
        }
    }

    pub(super) async fn authorize_preparation(
        &self,
        request: &layer3_adapter::wire::RequestFrame,
    ) -> Result<()> {
        use layer3_adapter::wire::RequestFrame;
        if matches!(request, RequestFrame::WorkspaceSetup(setup)
            if setup.operation_id.ends_with(":credential-setup:v1"))
        {
            return self.require_credentialed().await;
        }
        if matches!(
            request,
            RequestFrame::PrepareWorkspace(_)
                | RequestFrame::WorkspaceSetup(_)
                | RequestFrame::AddWorktree(_)
                | RequestFrame::MaterializeAgentHome(_)
                | RequestFrame::OpenAgent(_)
                | RequestFrame::CacheSkillArchive(_)
        ) {
            self.require_preparation().await
        } else {
            self.require_credentialed().await
        }
    }
    pub(crate) async fn ensure_workspace_idle(&self, workspace: &str) -> Result<()> {
        safe_component(workspace, "workspace name")?;
        let root = self.config.home.join(workspace);
        if self
            .agents
            .read()
            .await
            .values()
            .any(|agent| Path::new(&agent.launch.cwd).starts_with(&root))
        {
            return Err(RuntimeError::rejected(
                "workspace_agent_open",
                "workspace still has an open agent",
            ));
        }
        if self
            .mutations
            .active(ProcessFilter::Workspace(root.to_string_lossy().into()))
            .await?
        {
            return Err(RuntimeError::rejected(
                "workspace_agent_open",
                "workspace has a durable agent open without a completed close",
            ));
        }
        Ok(())
    }

    pub(super) async fn ensure_worktree_idle(&self, worktree: &Path) -> Result<()> {
        if self
            .agents
            .read()
            .await
            .values()
            .any(|agent| Path::new(&agent.launch.cwd) == worktree)
        {
            return Err(RuntimeError::rejected(
                "worktree_agent_open",
                "worktree still has an open agent",
            ));
        }
        if self
            .mutations
            .active(ProcessFilter::Worktree(worktree.to_string_lossy().into()))
            .await?
        {
            return Err(RuntimeError::rejected(
                "worktree_agent_open",
                "worktree has a durable agent open without a completed close",
            ));
        }
        Ok(())
    }

    pub(super) async fn require_credentialed(&self) -> Result<()> {
        match *self.phase.read().await {
            Phase::Credentialed => Ok(()),
            Phase::RestoreCredentialed => Err(RuntimeError::rejected(
                "restore_not_completed",
                "operation is fenced until the admitted checkpoint restore completes",
            )),
            Phase::Provisioned | Phase::Installed | Phase::RestorePending => {
                Err(RuntimeError::rejected(
                    "credential_not_installed",
                    "operation is not valid before credential delivery",
                ))
            }
        }
    }
}

pub(crate) type MutationEffect<'a, R> = Pin<Box<dyn Future<Output = Fenced<R>> + Send + 'a>>;
pub(crate) type MutationExecutor<P, R> =
    for<'a> fn(&'a Supervisor, &'a MutationPermit, bool, P) -> MutationEffect<'a, R>;

impl Supervisor {
    pub(crate) fn verify_mutation_runtime(&self, runtime: &RuntimeIdentity) -> Result<()> {
        if runtime.sandbox_id != self.config.sandbox_id
            || runtime.generation != self.config.generation
            || runtime.boot_id != self.boot_id
            || Some(&runtime.home_identity) != self.config.home_identity.as_ref()
        {
            return Err(RuntimeError::rejected(
                "runtime_mutation_identity",
                "mutation requires its exact runtime and resource identity",
            ));
        }
        Ok(())
    }

    pub(crate) fn mutation_worktree(&self, cwd: &str) -> Result<WorktreeTarget> {
        let (workspace, name) = crate::worktree::parse_path(&self.config.home, Path::new(cwd))
            .ok_or_else(|| {
                RuntimeError::rejected(
                    "runtime_mutation_identity",
                    "mutation worktree is outside the verified home",
                )
            })?;
        Ok(WorktreeTarget { workspace, name })
    }

    pub(crate) async fn dispatch_mutation<P, R>(
        &self,
        fence: u64,
        mutation: Mutation,
        payload: P,
        session: Option<&OwnerSession>,
        effect: MutationExecutor<P, R>,
    ) -> Fenced<R>
    where
        P: Send,
        R: DeserializeOwned + Serialize + Send,
    {
        // Keep concurrent requests from driving a Started effect twice.
        let owner = match session {
            Some(session) => Some(session.permit().await?),
            None => None,
        };
        let _operation = self.operation_gate.lock().await;
        if owner
            .as_ref()
            .and_then(|permit| permit.deadline())
            .is_some_and(|deadline| deadline <= tokio::time::Instant::now())
        {
            return Err(RuntimeError::rejected(
                "manager_ownership_stale",
                "transport ownership expired while waiting for dispatch",
            ));
        }
        let result = self
            .dispatch_admitted(fence, mutation, payload, effect)
            .await;
        drop(_operation);
        drop(owner);
        if let Some(session) = session {
            session.permit().await?;
        }
        result
    }

    async fn dispatch_admitted<P, R>(
        &self,
        fence: u64,
        mutation: Mutation,
        payload: P,
        effect: MutationExecutor<P, R>,
    ) -> Fenced<R>
    where
        R: DeserializeOwned + Serialize,
    {
        self.mutations.require_serving().await?;
        let _writer = self.removal_writer_guard()?;
        let ledger = self.mutations.mutation_ledger()?;
        let permit = match ledger.admit_mutation(fence, mutation).await? {
            Ok(permit) => permit,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let started = match ledger.begin_mutation(&permit).await? {
            Ok(MutationEntry::New) => false,
            Ok(MutationEntry::Started) => true,
            Ok(MutationEntry::Settled(outcome)) => return mutation_receipt(outcome).map(Ok),
            Err(refusal) => return Ok(Err(refusal)),
        };
        let result = effect(self, &permit, started, payload).await;
        let outcome = match &result {
            Ok(Ok(receipt)) => MutationOutcome::Completed {
                receipt: serde_json::to_value(receipt).map_err(|_| invalid_receipt())?,
            },
            Err(error) if !error.retryable => MutationOutcome::Failed {
                code: error.code.clone(),
                detail: error.detail.clone(),
            },
            _ => return result,
        };
        match ledger.finish_mutation(&permit, outcome).await? {
            Ok(()) => result,
            Err(refusal) => Ok(Err(refusal)),
        }
    }

    pub(crate) async fn rotate_credential_effect(
        &self,
        _permit: &MutationPermit,
        _started: bool,
        request: RotateCredentialPayload,
    ) -> Fenced<RotateCredentialReceipt> {
        let RotateCredentialPayload {
            rt_op_id,
            credential,
        } = request;
        self.install_credential(&layer3_adapter::CredentialFrame {
            operation_id: rt_op_id.clone(),
            value: credential.value,
            custody_generation: credential.custody_generation,
            github_route: credential.github_route,
        })
        .await?;
        Ok(Ok(RotateCredentialReceipt {
            rt_op_id,
            installed: true,
        }))
    }
}

fn mutation_receipt<R: DeserializeOwned>(outcome: MutationOutcome) -> Result<R> {
    match outcome {
        MutationOutcome::Completed { receipt } => {
            serde_json::from_value(receipt).map_err(|_| invalid_receipt())
        }
        MutationOutcome::Failed { code, detail }
        | MutationOutcome::Indeterminate { code, detail } => {
            Err(RuntimeError::recorded(code, detail, false))
        }
    }
}

fn invalid_receipt() -> RuntimeError {
    RuntimeError::unavailable(
        "runtime_mutation_receipt_invalid",
        "the runtime could not encode or decode its mutation receipt",
    )
}

#[cfg(test)]
mod mutation_tests {
    use super::*;
    use crate::mutation_ledger::{Descendants, MutationLifetime, MutationScope};
    use crate::supervisor::indexed_tests::fixture::retained_config;
    use crate::writer_fence::SupervisorBoundary;
    use layer3_adapter::owner_protocol::{
        OwnerConfirmation, TransportOwner, OWNER_PROTOCOL_VERSION, RECEIVER_LEASE_MS,
    };
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    use std::time::Duration;

    async fn confirmed_owner(supervisor: &Supervisor, epoch: u64) -> OwnerSession {
        let owner = TransportOwner {
            protocol: OWNER_PROTOCOL_VERSION,
            epoch,
            instance_id: format!("instance-{epoch}"),
            agent_id: "agent".into(),
        };
        let registry = &supervisor.manager_ownership;
        let challenge = registry.challenge(owner.clone()).await.unwrap();
        registry
            .confirm(OwnerConfirmation {
                owner: owner.clone(),
                nonce: challenge.nonce,
            })
            .await
            .unwrap();
        registry.session("agent", Some(owner)).await.unwrap()
    }

    #[tokio::test(start_paused = true)]
    async fn expired_receiver_cannot_acknowledge_a_completed_effect() {
        let root = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("cma-expired-receiver-{}", uuid::Uuid::new_v4()));
        let supervisor = Supervisor::start(retained_config(&root), SupervisorBoundary::default())
            .await
            .unwrap();
        let attempts = Arc::new(AtomicUsize::new(0));
        let effect: MutationExecutor<Arc<AtomicUsize>, serde_json::Value> =
            |_supervisor, _permit, started, attempts| {
                Box::pin(async move {
                    assert!(!started);
                    let sequence = attempts.fetch_add(1, Ordering::Relaxed) + 1;
                    tokio::time::advance(Duration::from_millis(RECEIVER_LEASE_MS)).await;
                    Ok(Ok(serde_json::json!({"effect_sequence": sequence})))
                })
            };
        let mutation = Mutation {
            scope: MutationScope::AgentSlot {
                workspace: "workspace".into(),
                slot: "agent".into(),
            },
            action: "fixture_effect",
            rt_op_id: "1".repeat(64),
            originating_fence: 1,
            fingerprint: [1; 32],
            descendants: Descendants::Preserve,
            lifetime: MutationLifetime::Home,
            historical_workspace: Some("project".into()),
            historical_worktree: Some("agent".into()),
        };

        let original = confirmed_owner(&supervisor, 1).await;
        let expired = supervisor
            .dispatch_mutation(
                1,
                mutation.clone(),
                attempts.clone(),
                Some(&original),
                effect,
            )
            .await
            .unwrap_err();
        assert_eq!(expired.code, "manager_ownership_stale");

        let current = confirmed_owner(&supervisor, 2).await;
        let receipt = supervisor
            .dispatch_mutation(2, mutation, attempts.clone(), Some(&current), effect)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(receipt, serde_json::json!({"effect_sequence": 1}));
        assert_eq!(attempts.load(Ordering::Relaxed), 1);
        drop(supervisor);
        std::fs::remove_dir_all(root).unwrap();
    }
}
