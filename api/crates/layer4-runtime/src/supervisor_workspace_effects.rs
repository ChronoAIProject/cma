//! Contract-4 workspace effects run inside the supervisor's admitted operation
//! and persistent-home writer guards. Publication rechecks the durable permit.
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use layer3_adapter::wire::v4::{
    InitializeWorkspacePayload, InitializeWorkspaceReceipt, RemoveWorkspacePayload,
    RemoveWorkspaceReceipt, StopAgentPayload,
};
use layer3_adapter::AgentSlot;

use super::{agent::receipts::SlotBinding, Supervisor};
use crate::failure::{Result, RuntimeError};
use crate::mutation_ledger::{Fenced, MutationPermit};
use crate::mutation_store::ProcessFilter;
use crate::workspace_removal_paths::{checked_directory, inspect_live, Presence};
use crate::workspace_source::{staging, trash};

impl Supervisor {
    pub(crate) async fn initialize_workspace_effect(
        &self,
        permit: &MutationPermit,
        _started: bool,
        request: InitializeWorkspacePayload,
    ) -> Fenced<InitializeWorkspaceReceipt> {
        let plan = &request.workspace;
        if plan.name == "workspace"
            && plan.source == layer3_adapter::WorkspaceSource::Init
            && plan.repository_connection_id.is_none()
            && request.setup.commands.is_empty()
        {
            self.require_preparation().await?;
        } else {
            self.require_credentialed().await?;
        }
        crate::persistent_home::verify(&self.config)?;
        staging::validate(&request)?;
        let ledger = self.mutations.mutation_ledger()?;
        let prune_workspace_id = request.workspace.workspace_id.clone();
        let prune_workspace_name = request.workspace.name.clone();
        let config = &self.config;
        let operation = &request.rt_op_id;
        let plan = &request.setup;
        let workspace_name = &request.workspace.name;
        let recovery_request = &request;
        let recovery_ledger = &ledger;
        let stage = staging::begin(config, &request, |cwd| async move {
            crate::install::join_workspace_setup_with_writers(
                config,
                operation,
                &cwd,
                self.workspace_setup_siblings(workspace_name),
            )
            .await
            .map_err(|error| {
                RuntimeError::unavailable("workspace_cleanup_unconfirmed", error.detail)
            })?;
            let config = config.clone();
            let request = recovery_request.clone();
            recovery_ledger
                .publish_mutation(permit, move || {
                    staging::isolate_incomplete(&config, &request)
                })
                .await
        })
        .await;
        let prepared = match stage {
            Ok(Ok(mut stage)) => stage
                .setup(config, plan, |cwd| async move {
                    crate::install::run_workspace_setup_with_writers(
                        config,
                        operation,
                        &cwd,
                        plan,
                        self.workspace_setup_siblings(workspace_name),
                    )
                    .await
                })
                .await
                .map(|()| stage),
            Ok(Err(refusal)) => return Ok(Err(refusal)),
            Err(error) => Err(error),
        };
        let stage = match prepared {
            Ok(stage) => stage,
            Err(error) if !error.retryable => {
                // An uncertain script is never replayed. Only proven writer
                // absence permits the staging directory to enter trash.
                let cwd = config
                    .home
                    .join(".cma/staging")
                    .join(operation)
                    .join("checkout")
                    .join(&request.workspace.name);
                let has_discard_evidence =
                    staging::can_discard_without_setup_join(config, &request);
                if !has_discard_evidence {
                    crate::install::join_workspace_setup_with_writers(
                        config,
                        operation,
                        &cwd,
                        self.workspace_setup_siblings(workspace_name),
                    )
                    .await?;
                }
                let config = self.config.clone();
                match ledger
                    .publish_mutation(permit, move || {
                        if has_discard_evidence
                            && !staging::can_discard_without_setup_join(&config, &request)
                        {
                            return Err(RuntimeError::unavailable(
                                "workspace_cleanup_unconfirmed",
                                "workspace setup evidence changed before discard",
                            ));
                        }
                        staging::discard(&config, &request)
                    })
                    .await?
                {
                    Ok(()) => {
                        return Err(RuntimeError::rejected(
                            "workspace_initialize_discarded",
                            format!("{}: {}", error.code, error.detail),
                        ));
                    }
                    Err(refusal) => return Ok(Err(refusal)),
                }
            }
            Err(error) => return Err(error),
        };
        let config = self.config.clone();
        ledger
            .publish_mutation(permit, move || {
                let receipt = stage.publish()?;
                super::agent_validation::conflict_evidence::prune_workspace_conflict_cleanup_evidence(
                    &config,
                    &prune_workspace_id,
                    &prune_workspace_name,
                )?;
                Ok(receipt)
            })
            .await
    }

    async fn workspace_setup_siblings(&self, workspace: &str) -> Vec<(i32, u64)> {
        self.agents
            .read()
            .await
            .values()
            .filter_map(|process| {
                let (name, _) =
                    crate::worktree::parse_path(&self.config.home, Path::new(&process.launch.cwd))?;
                if name == workspace {
                    return None;
                }
                process.verified_writer_identity()
            })
            .collect()
    }

    pub(crate) async fn remove_workspace_effect(
        &self,
        permit: &MutationPermit,
        started: bool,
        request: RemoveWorkspacePayload,
    ) -> Fenced<RemoveWorkspaceReceipt> {
        self.require_credentialed().await?;
        crate::persistent_home::verify(&self.config)?;
        let ledger = self.mutations.mutation_ledger()?;
        let presence = inspect_live(&self.config.home, &request.workspace_id, &request.name)?;
        if presence == Presence::Successor && !started {
            return Err(lineage_error());
        }
        if let Err(refusal) = self
            .retry_workspace_conflicting_worktree_cleanups(permit, &request.workspace_id)
            .await?
        {
            return Ok(Err(refusal));
        }
        let (requested, absent) = match self
            .workspace_child_inventory(permit, &request, presence)
            .await?
        {
            Ok(inventory) => inventory,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let rt_op_id = request.rt_op_id.clone();
        let name = request.name.clone();
        let mut removal = trash::PendingRemoval::new(request, requested.clone())?;
        for slot in &absent {
            removal.confirm_absent(slot)?;
        }
        for slot in requested.difference(&absent) {
            #[cfg(all(test, target_os = "linux"))]
            wait_at_stop_gate(&self.config.home, slot).await;
            let result = self
                .stop_agent_effect(
                    permit,
                    started,
                    StopAgentPayload {
                        rt_op_id: rt_op_id.clone(),
                        slot: slot.clone(),
                    },
                )
                .await?;
            let receipt = match result {
                Ok(receipt) => receipt,
                Err(refusal) => return Ok(Err(refusal)),
            };
            if &receipt.slot != slot {
                return Err(unconfirmed());
            }
            removal.confirm(receipt)?;
        }
        if presence != Presence::Successor {
            self.ensure_workspace_idle(&name).await?;
        }
        let home = self.config.home.clone();
        ledger
            .publish_mutation(permit, move || removal.publish(&home))
            .await
    }

    async fn workspace_child_inventory(
        &self,
        permit: &MutationPermit,
        request: &RemoveWorkspacePayload,
        presence: Presence,
    ) -> Fenced<(BTreeSet<AgentSlot>, BTreeSet<AgentSlot>)> {
        let requested = requested_slots(&request.agent_slots)?;
        let workspace = self.config.home.join(&request.name);
        let known = workspace_slot_bindings(&self.config, request)?;
        let live = self.agents.read().await;
        let dormant = self.dormant_slots.read().await;
        for (slot, cwd) in live
            .iter()
            .map(|(slot, process)| (slot, process.launch.cwd.as_str()))
            .chain(
                dormant
                    .iter()
                    .map(|(slot, slot_info)| (slot, slot_info.resources.worktree_path.as_str())),
            )
        {
            let in_workspace = Path::new(cwd).starts_with(&workspace);
            match known.get(slot).copied() {
                Some(true) if in_workspace && requested.contains(slot) => {}
                Some(false)
                    if !requested.contains(slot)
                        && (!in_workspace || presence == Presence::Successor) => {}
                None if !in_workspace && !requested.contains(slot) => {}
                _ => return Err(lineage_error()),
            }
        }
        drop(dormant);
        drop(live);
        let mut absent = BTreeSet::new();
        let ledger = self.mutations.mutation_ledger()?;
        for slot in &requested {
            if known.contains_key(slot) {
                continue;
            }
            match ledger
                .workspace_slot_absent(permit, &request.workspace_id, slot.as_str())
                .await?
            {
                Ok(true) => {
                    absent.insert(slot.clone());
                    continue;
                }
                Ok(false) => {}
                Err(refusal) => return Ok(Err(refusal)),
            }
            match self
                .workspace_slot_conflict_cleaned(permit, &request.workspace_id, &request.name, slot)
                .await?
            {
                Ok(true) => {
                    absent.insert(slot.clone());
                }
                Ok(false) => return Err(lineage_error()),
                Err(refusal) => return Ok(Err(refusal)),
            }
        }
        verify_inventory(&known, &requested, &absent)?;
        // The historical projection has no canonical Workspace ID. Destructive
        // admission must hold unresolved legacy rows rather than guess lineage.
        if presence != Presence::Successor
            && self
                .mutations
                .active(ProcessFilter::Workspace(
                    workspace.to_string_lossy().into_owned(),
                ))
                .await?
        {
            return Err(unconfirmed());
        }
        Ok(Ok((requested, absent)))
    }

    /// Sweep the durable Home and any separate runtime-state trash. Runtime
    /// shutdown waits for in-flight isolated sweeps before releasing custody.
    pub(crate) fn start_workspace_sweeper(self: &Arc<Self>) {
        #[cfg(all(test, target_os = "linux"))]
        if Self::workspace_sweep_paused_for_test(&self.config.home) {
            return;
        }
        let weak = Arc::downgrade(self);
        let config = self.config.clone();
        tokio::spawn(async move {
            let lock_path = config.state_root.join("workspace-trash-sweeper.lock");
            let lock = loop {
                if weak.upgrade().is_none() {
                    return;
                }
                match OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create(true)
                    .truncate(false)
                    .mode(0o600)
                    .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
                    .open(&lock_path)
                {
                    Ok(file)
                        if file.metadata().is_ok_and(|m| m.is_file() && m.len() == 0)
                            && file.try_lock().is_ok() =>
                    {
                        break file
                    }
                    Ok(_) => tracing::debug!("workspace trash sweeper custody busy or unsafe"),
                    Err(error) => {
                        tracing::warn!(%error, "workspace trash sweeper custody unavailable")
                    }
                }
                tokio::time::sleep(Duration::from_secs(1)).await;
            };
            let (shutdown, receiver) = tokio::sync::watch::channel(false);
            let runtime = tokio::runtime::Handle::current();
            let custody = weak.clone();
            let legacy = crate::workspace_journal::LegacyTrash {
                config: config.clone(),
                read_indexed: Some(Box::new(move |operation| {
                    let supervisor = custody.upgrade().ok_or_else(unconfirmed)?;
                    let ledger = match supervisor.mutations.mutation_ledger() {
                        Ok(ledger) => ledger,
                        Err(error) if error.code == "runtime_mutation_ledger_required" => {
                            return Ok(None)
                        }
                        Err(error) => return Err(error),
                    };
                    runtime.block_on(ledger.trash_receipt_evidence(operation.to_owned()))
                })),
            };
            let mut workers = vec![tokio::spawn(trash::run_sweeper(
                config.home.clone(),
                Some(Arc::new(legacy)),
                receiver.clone(),
            ))];
            if config.state_root != config.home {
                workers.push(tokio::spawn(trash::run_sweeper(
                    config.state_root.clone(),
                    None,
                    receiver,
                )));
            }
            loop {
                tokio::time::sleep(Duration::from_secs(1)).await;
                let Some(supervisor) = weak.upgrade() else {
                    break;
                };
                if supervisor.mutations.verify().is_err()
                    || crate::persistent_home::verify(&config).is_err()
                    || workers.iter().any(tokio::task::JoinHandle::is_finished)
                {
                    break;
                }
            }
            if shutdown.send(true).is_err() {
                tracing::warn!("workspace trash worker exited before shutdown");
            }
            for worker in workers {
                if let Err(error) = worker.await {
                    tracing::warn!(%error, "workspace trash worker join failed");
                }
            }
            drop(lock);
        });
    }
}

fn workspace_slot_bindings(
    config: &crate::config::RuntimeConfig,
    request: &RemoveWorkspacePayload,
) -> Result<BTreeMap<AgentSlot, bool>> {
    checked_directory(&config.home, Path::new(""))?;
    for relative in [".cma", ".cma/agents"] {
        if !staging::exists(&config.home.join(relative))? {
            return Ok(BTreeMap::new());
        }
        checked_directory(&config.home, Path::new(relative))?;
    }
    let mut slots = BTreeMap::new();
    let entries = fs::read_dir(config.home.join(".cma/agents")).map_err(inventory_io)?;
    for entry in entries {
        let entry = entry.map_err(inventory_io)?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| lineage_error())?;
        crate::paths::safe_component(&name, "workspace slot inventory")?;
        if !entry.file_type().map_err(inventory_io)?.is_dir() {
            return Err(lineage_error());
        }
        let slot = AgentSlot::new(name);
        if let Some(binding) = SlotBinding::read(config, &slot)? {
            let owns = binding.workspace == request.workspace_id;
            if owns && binding.worktree.workspace != request.name {
                return Err(lineage_error());
            }
            slots.insert(slot, owns);
        }
    }
    Ok(slots)
}

fn verify_inventory(
    known: &BTreeMap<AgentSlot, bool>,
    requested: &BTreeSet<AgentSlot>,
    absent: &BTreeSet<AgentSlot>,
) -> Result<()> {
    if requested
        .iter()
        .any(|slot| known.get(slot) != Some(&true) && !absent.contains(slot))
    {
        return Err(lineage_error());
    }
    if known
        .iter()
        .any(|(slot, owns)| *owns != requested.contains(slot))
    {
        return Err(lineage_error());
    }
    Ok(())
}

fn requested_slots(slots: &[AgentSlot]) -> Result<BTreeSet<AgentSlot>> {
    let mut requested = BTreeSet::new();
    for slot in slots {
        crate::paths::safe_component(slot.as_str(), "workspace child slot")?;
        if !requested.insert(slot.clone()) {
            return Err(lineage_error());
        }
    }
    Ok(requested)
}

fn lineage_error() -> RuntimeError {
    RuntimeError::rejected(
        "workspace_removal_lineage_changed",
        "workspace or child inventory differs from the admitted lineage",
    )
}

fn unconfirmed() -> RuntimeError {
    RuntimeError::unavailable(
        "workspace_child_finality_unconfirmed",
        "workspace removal requires all owned child processes to be joined",
    )
}

fn inventory_io(error: std::io::Error) -> RuntimeError {
    RuntimeError::unavailable("workspace_child_inventory_unavailable", error.to_string())
}

#[cfg(all(test, target_os = "linux"))]
pub(super) struct StopGate {
    home: std::path::PathBuf,
    slot: AgentSlot,
    pub(super) entered: tokio::sync::Notify,
    pub(super) release: tokio::sync::Notify,
}

#[cfg(all(test, target_os = "linux"))]
static STOP_GATE: std::sync::Mutex<Option<Arc<StopGate>>> = std::sync::Mutex::new(None);

#[cfg(all(test, target_os = "linux"))]
pub(super) fn pause_at_stop(home: &Path, slot: AgentSlot) -> Arc<StopGate> {
    let gate = Arc::new(StopGate {
        home: home.to_owned(),
        slot,
        entered: tokio::sync::Notify::new(),
        release: tokio::sync::Notify::new(),
    });
    assert!(STOP_GATE.lock().unwrap().replace(gate.clone()).is_none());
    gate
}

#[cfg(all(test, target_os = "linux"))]
async fn wait_at_stop_gate(home: &Path, slot: &AgentSlot) {
    let gate = STOP_GATE
        .lock()
        .unwrap()
        .take_if(|gate| gate.home == home && &gate.slot == slot);
    if let Some(gate) = gate {
        gate.entered.notify_one();
        gate.release.notified().await;
    }
}

#[cfg(test)]
#[path = "supervisor_workspace_effects/tests.rs"]
mod tests;
