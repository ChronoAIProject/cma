use layer3_adapter::AgentSlot;

use super::agent::receipts::SlotBinding;
use super::Supervisor;
use crate::failure::{Result, RuntimeError};
use crate::paths::safe_component;

impl Supervisor {
    pub(crate) fn removal_writer_guard(&self) -> Result<Option<std::fs::File>> {
        if self.config.home_identity.is_none() {
            return Ok(None);
        }
        crate::workspace_removal_writer::guard(&self.config, &self.boot_id).map(Some)
    }

    /// The caller holds the operation and removal-writer guards.
    pub(crate) async fn ensure_historical_workspace_removal_idle(
        &self,
        workspace_id: &str,
        workspace_name: &str,
    ) -> Result<()> {
        self.ensure_workspace_idle(workspace_name).await?;
        let home = &self.config.home;
        let agent_root = home.join(".cma/agents");
        if !crate::agent_home::existing_parents_are_directories(home, &agent_root)? {
            return Ok(());
        }
        for entry in std::fs::read_dir(agent_root).map_err(writer_inventory_io)? {
            let entry = entry.map_err(writer_inventory_io)?;
            let name = entry.file_name().into_string().map_err(|_| {
                RuntimeError::rejected(
                    "workspace_writer_inventory_invalid",
                    "invalid Agent slot name",
                )
            })?;
            if !entry.file_type().map_err(writer_inventory_io)?.is_dir() {
                return Err(RuntimeError::rejected(
                    "workspace_writer_inventory_invalid",
                    "Agent slot inventory contains a non-directory",
                ));
            }
            let Some(binding) = SlotBinding::read(&self.config, &AgentSlot::new(name))? else {
                continue;
            };
            if binding.writer.is_some() {
                safe_component(&binding.workspace, "workspace id")?;
                safe_component(&binding.worktree.workspace, "workspace name")?;
                safe_component(&binding.worktree.name, "worktree name")?;
                if binding.workspace == workspace_id || binding.worktree.workspace == workspace_name
                {
                    return Err(RuntimeError::rejected(
                        "workspace_agent_open",
                        "workspace has a recorded Agent writer without a completed Stop",
                    ));
                }
            }
        }
        Ok(())
    }
}

fn writer_inventory_io(error: std::io::Error) -> RuntimeError {
    RuntimeError::unavailable("workspace_writer_inventory_unavailable", error.to_string())
}
