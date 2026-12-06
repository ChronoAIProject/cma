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
        // reenters the effect. Startup only restores the serving ledger.
        crate::workspace_runtime::recover_locked(&self.config, self).await
    }
}
