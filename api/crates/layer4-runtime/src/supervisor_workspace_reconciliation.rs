use std::path::{Path, PathBuf};

use cma_runtime_wire::agent::AgentSlot;

use super::agent::receipts::SlotBinding;
use super::Supervisor;
use crate::config::RuntimeConfig;
use crate::failure::{Result, RuntimeError};
use crate::paths::safe_component;

impl Supervisor {
    pub(crate) fn removal_writer_guard(&self) -> Result<Option<std::fs::File>> {
        if self.config.home_identity.is_none() {
            return Ok(None);
        }
        crate::workspace_removal_writer::guard(&self.config, &self.boot_id).map(Some)
    }

    pub(crate) fn removal_writer_shared_guard(&self) -> Result<Option<std::fs::File>> {
        if self.config.home_identity.is_none() {
            return Ok(None);
        }
        crate::workspace_removal_writer::guard_shared(&self.config, &self.boot_id).map(Some)
    }

    /// The caller holds the operation and removal-writer guards.
    pub(crate) async fn ensure_historical_workspace_removal_idle(
        &self,
        workspace_id: &str,
        workspace_name: &str,
    ) -> Result<()> {
        self.ensure_workspace_idle(workspace_name).await?;
        let home = &self.config.home;
        let workspace_root = home.join(workspace_name);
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
            let binding = match SlotBinding::read(&self.config, &AgentSlot::new(name)) {
                Ok(Some(binding)) => binding,
                Ok(None) => continue,
                // The slot reader can reject mismatched resource paths before the writer check.
                Err(error) if error.code == "agent_slot_identity_changed" => {
                    return Err(writer_unconfirmed());
                }
                Err(error) => return Err(error),
            };
            let Some(worktree) = verified_writer_worktree(&self.config, &binding)? else {
                continue;
            };
            if binding.workspace == workspace_id || worktree.starts_with(&workspace_root) {
                return Err(RuntimeError::rejected(
                    "workspace_agent_open",
                    "workspace has a recorded Agent writer without a completed Stop",
                ));
            }
        }
        Ok(())
    }
}

pub(super) fn verified_writer_worktree(
    config: &RuntimeConfig,
    binding: &SlotBinding,
) -> Result<Option<PathBuf>> {
    if binding.writer.is_none() {
        return Ok(None);
    }
    let resources = binding.resources.as_ref().ok_or_else(writer_unconfirmed)?;
    for (component, field) in [
        (binding.workspace.as_str(), "workspace id"),
        (binding.worktree.workspace.as_str(), "workspace name"),
        (binding.worktree.name.as_str(), "worktree name"),
    ] {
        safe_component(component, field).map_err(|_| writer_unconfirmed())?;
    }
    let worktree = crate::worktree::expected_path(
        &config.home,
        &binding.worktree.workspace,
        &binding.worktree.name,
    );
    // The process launches from the prepared resources, so neither record
    // can prove the writer is outside the removal target on its own.
    if resources.agent_id != binding.slot
        || Path::new(&resources.home) != config.agent_home(binding.slot.as_str())
        || Path::new(&resources.worktree_path) != worktree
    {
        return Err(writer_unconfirmed());
    }
    Ok(Some(worktree))
}

fn writer_unconfirmed() -> RuntimeError {
    RuntimeError::unavailable(
        "workspace_writer_unconfirmed",
        "recorded Agent writer does not have matching prepared resources",
    )
}

fn writer_inventory_io(error: std::io::Error) -> RuntimeError {
    RuntimeError::unavailable("workspace_writer_inventory_unavailable", error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::supervisor::agent::receipts::SlotWriter;
    use crate::supervisor::indexed_tests::fixture::retained_config;
    use crate::workspace_journal::{self, Begin};
    use crate::writer_fence::SupervisorBoundary;
    use cma_runtime_wire::wire::v4::{PreparedAgentResources, WorktreeTarget};
    use cma_runtime_wire::workspace::{WorkspaceRemoveReceipt, WorkspaceRemoveRequest};

    #[tokio::test]
    async fn historical_removal_waits_for_unambiguous_writer_resources() {
        let root = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("cma-workspace-writer-{}", uuid::Uuid::new_v4()));
        let config = retained_config(&root);
        let supervisor = Supervisor::start(config.clone(), SupervisorBoundary::default())
            .await
            .unwrap();
        let target = config.home.join("target");
        std::fs::create_dir_all(target.join(".git/info")).unwrap();
        std::fs::write(target.join(".git/info/cma-workspace-id"), "target_id").unwrap();
        let sibling_worktree = crate::worktree::expected_path(&config.home, "sibling", "writer");
        std::fs::create_dir_all(&sibling_worktree).unwrap();
        let sibling_sentinel = sibling_worktree.join("sentinel");
        std::fs::write(&sibling_sentinel, "sibling writer").unwrap();

        let removal =
            WorkspaceRemoveRequest::new("workspace:target_id:remove:v1", "target_id", "target");
        let journal = || {
            workspace_journal::begin::<WorkspaceRemoveReceipt, _>(
                &config.state_root,
                &config.home,
                config.allow_local_git,
                &config.sandbox_id,
                &removal.workspace_id,
                "remove",
                &removal.operation_id,
                &removal.request_sha256,
                &removal,
            )
            .unwrap()
        };
        assert!(matches!(journal(), Begin::New(_)));
        let slot = AgentSlot::new("writer");
        let operation = "a".repeat(64);
        let make_binding =
            |workspace_id: &str, workspace_name: &str, launch_workspace: Option<&str>| {
                SlotBinding {
                    slot: slot.clone(),
                    workspace: workspace_id.into(),
                    worktree: WorktreeTarget {
                        workspace: workspace_name.into(),
                        name: slot.as_str().into(),
                    },
                    operation: operation.clone(),
                    resources: launch_workspace.map(|name| PreparedAgentResources {
                        agent_id: slot.clone(),
                        worktree_path: crate::worktree::expected_path(
                            &config.home,
                            name,
                            slot.as_str(),
                        )
                        .to_str()
                        .unwrap()
                        .into(),
                        branch: crate::worktree::slot_branch(slot.as_str(), &operation),
                        base_commit: "b".repeat(40),
                        home: config.agent_home(slot.as_str()).to_str().unwrap().into(),
                    }),
                    home_identity: None,
                    home_plan_digest: None,
                    home_adoption: None,
                    worktree_identity: None,
                    worktree_stage_attempt: 0,
                    worktree_conflict_cleanup: false,
                    checkout_refusal: None,
                    registration: None,
                    conversation: None,
                    writer: Some(SlotWriter {
                        boot: "c".repeat(32),
                        operation: operation.clone(),
                    }),
                }
            };

        let unrelated = make_binding("sibling_id", "sibling", Some("sibling"));
        let mut wrong_slot = unrelated.clone();
        wrong_slot.resources.as_mut().unwrap().agent_id = AgentSlot::new("other-writer");
        let mut wrong_home = unrelated.clone();
        wrong_home.resources.as_mut().unwrap().home =
            config.agent_home("other-writer").to_str().unwrap().into();
        for record in [
            make_binding("sibling_id", "sibling", Some("target")),
            make_binding("target_id", "target", Some("sibling")),
            make_binding("sibling_id", "sibling", None),
            wrong_slot,
            wrong_home,
        ] {
            record.write(&config).unwrap();
            supervisor.recover_journals().await.unwrap();
            assert!(matches!(journal(), Begin::Started(_)));
            assert!(target.is_dir());
            assert_eq!(
                std::fs::read_to_string(&sibling_sentinel).unwrap(),
                "sibling writer"
            );
        }

        unrelated.write(&config).unwrap();
        supervisor.recover_journals().await.unwrap();
        let Begin::Completed(receipt) = journal() else {
            panic!("verified sibling writer must not block historical removal");
        };
        assert_eq!(receipt.request_sha256, removal.request_sha256);
        assert!(!target.exists());
        assert_eq!(
            std::fs::read_to_string(sibling_sentinel).unwrap(),
            "sibling writer"
        );
        drop(supervisor);
        std::fs::remove_dir_all(root).unwrap();
    }
}
