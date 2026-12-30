use super::{Phase, Supervisor};
use crate::config::RuntimeConfig;
use crate::failure::{Result, RuntimeError};
use crate::install_state::{self, RecoveryState};
use crate::persistent_home::Binding;
use cma_runtime::decisions::reconcile_install_phase;
use cma_runtime::serving_recovery::{
    observed_installation_phase, shared_file_execution_step, shared_read_request, FileReadRequest,
    HomeReadEvidence, HomeReadStep, ObservedInstallation,
};

// formal: blocked — std::fs and Serde supply installation state and retained Home readiness to serving_recovery::observed_installation_phase. | serving_recovery::installation_phase_preserves_retained_readiness_and_inherited_refusal
pub(super) fn recover_installation_phase(
    config: &RuntimeConfig,
    home: Option<&Binding>,
) -> Result<Phase> {
    let state = crate::install::recover(config)?;
    let record = install_state::inspect(config)?;
    let ready = home
        .map(|binding| binding.installation_ready(record.as_ref()))
        .transpose()?;
    let state = match state {
        RecoveryState::Absent => ObservedInstallation::Absent,
        RecoveryState::Completed => ObservedInstallation::Completed,
        RecoveryState::Inherited(_) => ObservedInstallation::Inherited,
        RecoveryState::Terminal => ObservedInstallation::Terminal,
    };
    observed_installation_phase(state, ready).ok_or_else(|| {
        RuntimeError::rejected(
            "install_state_invalid",
            "retained home lacks its original completed installation evidence",
        )
    })
}

impl Supervisor {
    // formal: blocked — tokio::sync holds the gates selected by serving_recovery::shared_read_request and shared_file_execution_step. | serving_recovery::shared_file_execution_requires_all_observations_in_order
    pub(super) async fn execute_on_serving_home(
        &self,
        request: cma_runtime_wire::wire::RequestFrame,
    ) -> Result<cma_runtime_wire::wire::ResponseFrame> {
        use cma_runtime_wire::wire::RequestFrame;

        let candidate = match &request {
            RequestFrame::ListAgentFiles(r) => FileReadRequest::List {
                path: &r.path,
                protected: &r.protected_paths,
            },
            RequestFrame::ReadAgentFile(r) => FileReadRequest::Read {
                bound: r.home_identity.is_some(),
                path: &r.path,
                protected: &r.protected_paths,
            },
            _ => FileReadRequest::Other,
        };
        // Only ordinary published paths can overlap a slot effect.
        let bound_read = shared_read_request(candidate).is_some_and(|read| {
            crate::agent_filesystem::may_read_under_shared_gate(
                &self.config,
                read.protected,
                read.path,
            )
        });
        if bound_read {
            let _operation = self.operation_gate.read().await;
            let _writer = self.removal_writer_shared_guard()?;
            let _worktree = self.worktree_gate.lock().await;
            self.mutations.require_serving().await?;
            if self.file_home_is_settled()? {
                return self.execute(request).await;
            }
        }
        let _operation = self.operation_gate.write().await;
        self.recover_journals_locked().await?;
        // Recovery can require the exclusive writer. Recheck our boot after
        // reacquiring the gate and hold its claim through access to the bytes.
        let _writer = if bound_read {
            self.removal_writer_shared_guard()?
        } else {
            None
        };
        self.execute(request).await
    }

    // Installation replacement, legacy Workspace journals and conflicting
    // worktree cleanup can change published files. Reconcile them exclusively.
    fn file_home_is_settled(&self) -> Result<bool> {
        let home = self.require_bootstrap_binding()?;
        let Ok(installation) = install_state::inspect(&self.config) else {
            return Ok(false);
        };
        let mut evidence = HomeReadEvidence {
            installation_ready: home.installation_ready(installation.as_ref())?,
            journal_absent: None,
            conflicting_bindings: None,
            unbound_conflicts: None,
        };
        loop {
            match shared_file_execution_step(evidence) {
                HomeReadStep::Exclusive => return Ok(false),
                HomeReadStep::Shared => return Ok(true),
                HomeReadStep::InspectJournal => {
                    evidence.journal_absent =
                        Some(crate::workspace_journal::is_absent(&self.config.state_root));
                }
                HomeReadStep::InspectBindings => {
                    evidence.conflicting_bindings =
                        Some(self.pending_conflicting_worktree_bindings(None)?.len());
                }
                HomeReadStep::InspectUnbound => {
                    evidence.unbound_conflicts = Some(
                        super::agent_validation::conflict_evidence::collect_unbound_conflict_evidence(
                            &self.config,
                        )?.len(),
                    );
                }
            }
        }
    }

    pub(super) async fn recover_journals(&self) -> Result<()> {
        let _operation = self.operation_gate.write().await;
        self.recover_journals_locked().await
    }

    // formal: blocked — Read filesystem journals and hold the Tokio phase lock around checked reconciliation. | reconcile_install_phase_contract
    pub(super) async fn recover_journals_locked(&self) -> Result<()> {
        self.mutations.require_serving().await?;
        let home = crate::persistent_home::verify(&self.config)?;
        let durable = recover_installation_phase(&self.config, home.as_ref())?;
        let mut phase = self.phase.write().await;
        *phase = reconcile_install_phase(durable, *phase).ok_or_else(|| {
            RuntimeError::rejected(
                "install_state_invalid",
                "runtime lifecycle disagrees with its durable installation state",
            )
        })?;
        drop(phase);
        // Started v4 slot mutations resume when their admitted owner
        // reenters the effect. Startup restores the serving ledger, completes
        // already-committed conflicting worktree cleanups, and recovers legacy
        // workspace journals.
        self.recover_conflicting_worktree_cleanups().await?;
        crate::workspace_runtime::recover_locked(&self.config, self).await
    }

    async fn recover_conflicting_worktree_cleanups(&self) -> Result<()> {
        let pending = self.pending_conflicting_worktree_bindings(None)?;
        if !pending.is_empty() {
            let _writer = self.removal_writer_guard()?;
            let worktree_guard = self.worktree_gate.lock().await;
            for binding in &pending {
                match self
                    .recover_conflicting_worktree_binding(binding, &worktree_guard)
                    .await
                {
                    Ok(()) => {}
                    Err(error) if error.retryable => {
                        let branch = binding
                            .resources
                            .as_ref()
                            .map(|resources| resources.branch.as_str());
                        tracing::warn!(
                            event = "worktree_conflict_cleanup_deferred",
                            boot = self.boot_id(),
                            slot = binding.slot.as_str(),
                            workspace = binding.workspace.as_str(),
                            branch,
                            code = error.code.as_str(),
                            error = %error,
                            "deferring pending conflicting worktree cleanup after retryable error"
                        );
                    }
                    Err(error) => return Err(error),
                }
            }
        }
        self.prune_superseded_conflict_cleanup_evidence().await
    }
}
