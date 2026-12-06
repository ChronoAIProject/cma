use layer3_adapter::AgentSlot;

use super::agent::receipts::{slot_record_io, SlotBinding};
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
        let root = self.config.home.join(".cma/agents");
        if !crate::agent_home::existing_parents_are_directories(&self.config.home, &root)? {
            return Ok(());
        }
        let mut pending = Vec::new();
        for entry in std::fs::read_dir(&root).map_err(slot_record_io)? {
            let entry = entry.map_err(slot_record_io)?;
            if !entry.file_type().map_err(slot_record_io)?.is_dir() {
                continue;
            }
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let Ok(Some(binding)) = SlotBinding::read(&self.config, &AgentSlot::new(name)) else {
                continue;
            };
            if binding.worktree_conflict_cleanup {
                pending.push(binding);
            }
        }
        if pending.is_empty() {
            return Ok(());
        }
        let _writer = self.removal_writer_guard()?;
        let worktree_guard = self.worktree_gate.lock().await;
        for binding in pending {
            self.recover_conflicting_worktree_binding(binding, &worktree_guard)
                .await?;
        }
        Ok(())
    }
}
