use super::{Phase, Supervisor};
use crate::config::RuntimeConfig;
use crate::failure::{Result, RuntimeError};
use crate::install_state::{self, RecoveryState};
use crate::persistent_home::Binding;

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
    match state {
        RecoveryState::Completed | RecoveryState::Inherited(_) if ready => Ok(Phase::Installed),
        RecoveryState::Absent | RecoveryState::Terminal => Ok(Phase::Provisioned),
        _ => Err(RuntimeError::rejected(
            "install_state_invalid",
            "retained home lacks its original completed installation evidence",
        )),
    }
}

impl Supervisor {
    pub(super) async fn recover_journals(&self) -> Result<()> {
        let _operation = self.operation_gate.write().await;
        self.recover_journals_locked().await
    }

    pub(super) async fn recover_journals_locked(&self) -> Result<()> {
        self.mutations.require_serving().await?;
        let home = crate::persistent_home::verify(&self.config)?;
        let durable = recover_installation_phase(&self.config, home.as_ref())?;
        let mut phase = self.phase.write().await;
        match (durable, *phase) {
            (Phase::Installed, Phase::Provisioned) => *phase = Phase::Installed,
            (Phase::Installed, Phase::Installed | Phase::Credentialed)
            | (Phase::Provisioned, Phase::Provisioned) => {}
            _ => {
                return Err(RuntimeError::rejected(
                    "install_state_invalid",
                    "runtime lifecycle disagrees with its durable installation state",
                ));
            }
        }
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
