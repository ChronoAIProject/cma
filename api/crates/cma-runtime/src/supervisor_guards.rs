use std::{future::Future, io, path::Path, pin::Pin};

use cma_runtime_wire::wire::v4::{
    BootstrapPreparedRuntimePayload, BootstrapPreparedRuntimeReceipt, OpenAgentCompletePayload,
    OpenAgentCompleteReceipt, RotateCredentialPayload, RotateCredentialReceipt, RuntimeIdentity,
    WorktreeTarget,
};
use serde::{de::DeserializeOwned, Serialize};
use sha2::{Digest, Sha256};

use super::{Phase, Supervisor};
use crate::failure::{Result, RuntimeError};
use crate::manager_ownership::OwnerSession;
use crate::mutation_ledger::{Fenced, Mutation, MutationEntry, MutationOutcome, MutationPermit};
use crate::mutation_store::ProcessFilter;
use crate::paths::safe_component;

impl Supervisor {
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
        request: &cma_runtime_wire::wire::RequestFrame,
    ) -> Result<()> {
        use cma_runtime_wire::wire::RequestFrame;
        match request {
            RequestFrame::CacheSkillArchive(_) => self.require_preparation().await,
            RequestFrame::Resources => Ok(()),
            _ => self.require_credentialed().await,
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
            || self
                .dormant_slots
                .read()
                .await
                .values()
                .any(|slot| Path::new(&slot.resources.worktree_path).starts_with(&root))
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

    pub(super) async fn require_credentialed(&self) -> Result<()> {
        match *self.phase.read().await {
            Phase::Credentialed => Ok(()),
            Phase::Provisioned | Phase::Installed => Err(RuntimeError::rejected(
                "credential_not_installed",
                "operation is not valid before credential delivery",
            )),
        }
    }
}

pub(crate) type MutationEffect<'a, R> = Pin<Box<dyn Future<Output = Fenced<R>> + Send + 'a>>;
pub(crate) type MutationExecutor<P, R> =
    for<'a> fn(&'a Supervisor, &'a MutationPermit, bool, P) -> MutationEffect<'a, R>;

type ReplayValidator<R> = for<'a> fn(
    &'a Supervisor,
    &'a MutationPermit,
    &'a R,
) -> Pin<Box<dyn Future<Output = Result<()>> + Send + 'a>>;

pub(crate) struct MutationChecks<P, R> {
    before_admission: fn(&Supervisor, &P) -> Result<()>,
    on_replay: ReplayValidator<R>,
}

impl Supervisor {
    pub(crate) fn open_agent_checks(
    ) -> MutationChecks<OpenAgentCompletePayload, OpenAgentCompleteReceipt> {
        MutationChecks {
            before_admission: |supervisor, payload| {
                supervisor.validate_slot_launch_plan(&payload.launch)
            },
            on_replay: |supervisor, permit, receipt| {
                Box::pin(supervisor.validate_open_agent_receipt(permit, receipt))
            },
        }
    }

    pub(crate) fn prepared_bootstrap_checks(
    ) -> MutationChecks<BootstrapPreparedRuntimePayload, BootstrapPreparedRuntimeReceipt> {
        MutationChecks {
            before_admission: |supervisor, _| supervisor.require_bootstrap_binding().map(|_| ()),
            on_replay: |_, _, _| Box::pin(std::future::ready(Ok(()))),
        }
    }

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

    #[cfg(test)]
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
        self.dispatch_mutation_checked(fence, mutation, payload, session, effect, None)
            .await
    }

    #[cfg(test)]
    pub(crate) async fn dispatch_mutation_checked<P, R>(
        &self,
        fence: u64,
        mutation: Mutation,
        payload: P,
        session: Option<&OwnerSession>,
        effect: MutationExecutor<P, R>,
        checks: Option<MutationChecks<P, R>>,
    ) -> Fenced<R>
    where
        P: Send,
        R: DeserializeOwned + Serialize + Send,
    {
        let sessions: Vec<&OwnerSession> = session.into_iter().collect();
        self.dispatch_mutation_with_sessions(fence, mutation, payload, &sessions, effect, checks)
            .await
    }

    pub(crate) async fn dispatch_mutation_with_sessions<P, R>(
        &self,
        fence: u64,
        mutation: Mutation,
        payload: P,
        sessions: &[&OwnerSession],
        effect: MutationExecutor<P, R>,
        checks: Option<MutationChecks<P, R>>,
    ) -> Fenced<R>
    where
        P: Send,
        R: DeserializeOwned + Serialize + Send,
    {
        // Keep concurrent requests from driving a Started effect twice.
        // Validate every session before waiting, release precheck permits
        // so renewals and ownership confirmation are not blocked while queued,
        // then reacquire and hold all live permits under operation_gate.
        for session in sessions {
            session.permit().await?;
        }
        let operation = self.acquire_operation_gate(&mutation).await;
        let mut permits = Vec::with_capacity(sessions.len());
        for session in sessions {
            permits.push(session.permit().await?);
        }
        let result = self
            .dispatch_admitted(
                AdmittedMeta {
                    fence,
                    sessions,
                    shared_writer: operation.is_shared(),
                },
                mutation,
                payload,
                effect,
                checks,
            )
            .await;
        drop(operation);
        for session in sessions {
            session.check_current().await?;
        }
        drop(permits);
        result
    }

    // formal: blocked — Refuse mutation admission or settlement when any admitted session is superseded. | async and watch guards | The watch boundary supplies each sample to observed_session_step. The existing async selection still races the effect and cleans up a superseded slot. | supervisor::guards::mutation_tests::superseded_inflight_mutation_aborts_promptly_to_unblock_takeover_confirm
    async fn dispatch_admitted<P, R>(
        &self,
        meta: AdmittedMeta<'_>,
        mutation: Mutation,
        payload: P,
        effect: MutationExecutor<P, R>,
        checks: Option<MutationChecks<P, R>>,
    ) -> Fenced<R>
    where
        R: DeserializeOwned + Serialize,
    {
        if sessions_superseded(meta.sessions) {
            return Err(crate::manager_ownership::refused());
        }
        self.mutations.require_serving().await?;
        let _writer = if meta.shared_writer {
            self.removal_writer_shared_guard()?
        } else {
            self.removal_writer_guard()?
        };
        let ledger = self.mutations.mutation_ledger()?;
        if let Err(refusal) = ledger.check_mutation_fence(meta.fence, &mutation).await? {
            return Ok(Err(refusal));
        }
        self.mutations.authorize_retired_mutation(&mutation).await?;
        if let Some(checks) = &checks {
            (checks.before_admission)(self, &payload)?;
        }
        let rt_op_id = mutation.rt_op_id.clone();
        let (permit, entry) = match ledger
            .admit_and_begin_mutation(meta.fence, mutation)
            .await?
        {
            Ok(admitted) => admitted,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let started = match entry {
            MutationEntry::New => false,
            MutationEntry::Started => true,
            MutationEntry::Settled(outcome) => {
                crate::supervisor::mark_mutation_replayed();
                let receipt = mutation_receipt(outcome)?;
                if let Some(checks) = &checks {
                    (checks.on_replay)(self, &permit, &receipt).await?;
                }
                return Ok(Ok(receipt));
            }
        };
        let result = tokio::select! {
            biased;
            () = wait_any_superseded(meta.sessions) => None,
            result = effect(self, &permit, started, payload) => Some(result),
        };
        let Some(result) = result else {
            self.cleanup_superseded_slots(&rt_op_id).await;
            return Err(crate::manager_ownership::refused());
        };
        if sessions_superseded(meta.sessions) {
            self.cleanup_superseded_slots(&rt_op_id).await;
            return Err(crate::manager_ownership::refused());
        }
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

    async fn cleanup_superseded_slots(&self, rt_op_id: &str) {
        let processes: Vec<std::sync::Arc<super::agent::slot_v4::SlotProcess>> = {
            let agents = self.agents.read().await;
            agents
                .values()
                .filter_map(|entry| {
                    let process = entry.slot.as_ref()?;
                    (process.launch.operation_id == rt_op_id && !process.accepting_attachments())
                        .then(|| std::sync::Arc::clone(process))
                })
                .collect()
        };
        for process in processes {
            process.seal_and_kill_nonblocking();
        }
        self.dormant_slots
            .write()
            .await
            .retain(|_, slot| slot.rt_op_id != rt_op_id);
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
        self.install_credential(&rt_op_id, &credential).await?;
        Ok(Ok(RotateCredentialReceipt {
            rt_op_id,
            installed: true,
        }))
    }
}

pub(crate) fn mutation_fingerprint<T: Serialize>(payload: &T) -> Result<[u8; 32]> {
    struct DigestWriter(Sha256);
    impl io::Write for DigestWriter {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.update(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut digest = DigestWriter(Sha256::new());
    serde_json::to_writer(&mut digest, payload).map_err(|_| {
        RuntimeError::rejected(
            "runtime_mutation_payload",
            "could not fingerprint mutation payload",
        )
    })?;
    Ok(digest.0.finalize().into())
}

fn mutation_receipt<R: DeserializeOwned>(outcome: MutationOutcome) -> Result<R> {
    match outcome.into_result_parts() {
        Ok(receipt) => serde_json::from_value(receipt).map_err(|_| invalid_receipt()),
        Err((code, detail)) => Err(RuntimeError::recorded(code, detail, false)),
    }
}

struct AdmittedMeta<'a> {
    fence: u64,
    sessions: &'a [&'a OwnerSession],
    shared_writer: bool,
}

// formal: blocked — Read admitted sessions in order until the first supersession. | watch read lock | The indexed observer calls observed_owner_supersedes once at each requested position. observed_session_step decides when to stop. | supervisor::guards::mutation_tests::superseded_inflight_mutation_aborts_promptly_to_unblock_takeover_confirm
fn sessions_superseded(sessions: &[&OwnerSession]) -> bool {
    cma_runtime::observed_owner::any_observed_session_superseded(sessions, |_, session| {
        session.is_superseded()
    })
}

async fn wait_any_superseded(sessions: &[&OwnerSession]) {
    if sessions.is_empty() {
        std::future::pending::<()>().await;
        return;
    }
    let mut watchers: Vec<_> = sessions
        .iter()
        .map(|session| Box::pin(session.superseded()))
        .collect();
    std::future::poll_fn(|cx| {
        for watcher in &mut watchers {
            if watcher.as_mut().poll(cx).is_ready() {
                return std::task::Poll::Ready(());
            }
        }
        std::task::Poll::Pending
    })
    .await;
}

fn invalid_receipt() -> RuntimeError {
    RuntimeError::unavailable(
        "runtime_mutation_receipt_invalid",
        "the runtime could not encode or decode its mutation receipt",
    )
}

#[cfg(test)]
#[path = "supervisor_guards_tests.rs"]
mod mutation_tests;
