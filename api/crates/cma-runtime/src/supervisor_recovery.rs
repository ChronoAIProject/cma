use super::{Phase, Supervisor};
use crate::config::RuntimeConfig;
use crate::failure::{Result, RuntimeError};
use crate::install_state::{self, RecoveryState};
use crate::persistent_home::Binding;
use cma_runtime::decisions::{reconcile_install_phase, recover_install_phase};

// formal: blocked — Read exact retained installation evidence before choosing the phase. | recover_install_phase_contract
pub(super) fn recover_installation_phase(
    config: &RuntimeConfig,
    home: Option<&Binding>,
) -> Result<Phase> {
    let state = crate::install::recover(config)?;
    let record = install_state::inspect(config)?;
    let ready = match home {
        Some(binding) => binding.installation_ready(record.as_ref())?,
        None => state == RecoveryState::Completed,
    };
    recover_install_phase(
        matches!(
            state,
            RecoveryState::Completed | RecoveryState::Inherited(_)
        ),
        ready,
    )
    .ok_or_else(|| {
        RuntimeError::rejected(
            "install_state_invalid",
            "retained home lacks its original completed installation evidence",
        )
    })
}

impl Supervisor {
    // formal: blocked — Classify wire reads, acquire the corresponding gates and recover durable state. | shared_file_read_contract
    pub(super) async fn execute_on_serving_home(
        &self,
        request: layer3_adapter::wire::RequestFrame,
    ) -> Result<layer3_adapter::wire::ResponseFrame> {
        use layer3_adapter::wire::RequestFrame;

        let observed_path = match &request {
            RequestFrame::ListAgentFiles(r) => Some((&r.path, &r.protected_paths)),
            RequestFrame::ReadAgentFile(r) if r.home_identity.is_some() => {
                Some((&r.path, &r.protected_paths))
            }
            _ => None,
        };
        // Owner-only control and staging files can change inside a slot effect.
        // Only ordinary published paths can overlap that effect.
        let retained = self.has_retained_home();
        let shared_path = retained
            && observed_path.is_some_and(|(path, protected)| {
                crate::agent_filesystem::check_scope(&self.config, false, protected, path, false)
                    .is_ok()
            });
        let bound_read = cma_runtime::enforcement::may_use_shared_file_read(retained, shared_path);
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
        Ok(home.installation_ready(installation.as_ref())?
            && crate::workspace_journal::is_absent(&self.config.state_root)
            && self.pending_conflicting_worktree_bindings(None)?.is_empty()
            && super::agent_validation::conflict_evidence::collect_unbound_conflict_evidence(
                &self.config,
            )?
            .is_empty())
    }

    pub(super) async fn recover_journals(&self) -> Result<()> {
        let _operation = self.operation_gate.write().await;
        self.recover_journals_locked().await
    }

    // formal: blocked — Reconcile memory with durable installation under async locks. | reconcile_install_phase_contract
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
