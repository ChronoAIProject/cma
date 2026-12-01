//! Contract-4 workspace effects run inside the supervisor's admitted operation
//! and persistent-home writer guards. Publication rechecks the durable permit.
use std::collections::BTreeSet;
use std::fs::OpenOptions;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use layer3_adapter::wire::v4::{
    InitializeWorkspacePayload, InitializeWorkspaceReceipt, RemoveWorkspacePayload,
    RemoveWorkspaceReceipt, StopAgentPayload,
};
use layer3_adapter::AgentSlot;

use super::Supervisor;
use crate::failure::{Result, RuntimeError};
use crate::mutation_ledger::{Fenced, MutationPermit};
use crate::mutation_store::ProcessFilter;
use crate::workspace_removal_paths::{inspect_live, Presence};
use crate::workspace_source::{staging, trash};

impl Supervisor {
    pub(crate) async fn initialize_workspace_effect(
        &self,
        permit: &MutationPermit,
        _started: bool,
        request: InitializeWorkspacePayload,
    ) -> Fenced<InitializeWorkspaceReceipt> {
        self.require_credentialed().await?;
        crate::persistent_home::verify(&self.config)?;
        let ledger = self.mutations.mutation_ledger()?;
        let stage = match staging::prepare(&self.config, &request).await {
            Ok(stage) => stage,
            Err(error) if !error.retryable => {
                // An uncertain script is never replayed. Only proven writer
                // absence permits the staging directory to enter trash.
                self.writer_boundary
                    .require_no_writers()
                    .map_err(|detail| {
                        RuntimeError::unavailable("workspace_stage_writers_unconfirmed", detail)
                    })?;
                let config = self.config.clone();
                match ledger
                    .publish_mutation(permit, move || staging::discard(&config, &request))
                    .await?
                {
                    Ok(()) => return Err(error),
                    Err(refusal) => return Ok(Err(refusal)),
                }
            }
            Err(error) => return Err(error),
        };
        ledger
            .publish_mutation(permit, move || stage.publish())
            .await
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
        let requested = self.workspace_child_inventory(&request, presence).await?;
        let rt_op_id = request.rt_op_id.clone();
        let name = request.name.clone();
        let mut removal = trash::PendingRemoval::new(request, requested.clone())?;
        for slot in requested {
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
            if receipt.slot != slot {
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
        request: &RemoveWorkspacePayload,
        presence: Presence,
    ) -> Result<BTreeSet<AgentSlot>> {
        let requested = requested_slots(&request.agent_slots)?;
        let workspace = self.config.home.join(&request.name);
        let live = self.agents.read().await;
        for (slot, process) in live.iter() {
            let owns = presence != Presence::Successor
                && Path::new(&process.launch.cwd).starts_with(&workspace);
            if owns != requested.contains(slot) {
                return Err(lineage_error());
            }
        }
        drop(live);
        // Historical unresolved writers are never inferred to belong to an
        // absent slot. The ledger admission and A5's strict stop validate
        // current scope, and the post-stop inventory check closes the guard.
        if self
            .mutations
            .active(ProcessFilter::Workspace(
                workspace.to_string_lossy().into_owned(),
            ))
            .await?
            && requested.is_empty()
        {
            return Err(unconfirmed());
        }
        Ok(requested)
    }

    /// Start one worker for this durable home. A weak reference lets runtime
    /// shutdown close the task after any in-flight isolated sweep has joined.
    pub(crate) fn start_workspace_sweeper(self: &Arc<Self>) {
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
            let worker = tokio::spawn(trash::run_sweeper(config.home.clone(), receiver));
            loop {
                tokio::time::sleep(Duration::from_secs(1)).await;
                let Some(supervisor) = weak.upgrade() else {
                    break;
                };
                if supervisor.mutations.verify().is_err()
                    || crate::persistent_home::verify(&config).is_err()
                    || worker.is_finished()
                {
                    break;
                }
            }
            if shutdown.send(true).is_err() {
                tracing::warn!("workspace trash worker exited before shutdown");
            }
            if let Err(error) = worker.await {
                tracing::warn!(%error, "workspace trash worker join failed");
            }
            drop(lock);
        });
    }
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
