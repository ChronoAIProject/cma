//! The rows that a consented reopening binds beside its recovery snapshot.

use std::collections::{BTreeMap, BTreeSet};

use futures_util::TryStreamExt;
use layer2_core::sandbox::{
    agent_io::{AdmittedAgentCommand, CommandLane},
    store::SandboxStoreError,
    Agent, RetainedRecoverySnapshot, RetainedReopenSnapshot, SandboxUnpublishedRecoverySnapshot,
    Worktree,
};
use layer2_core::{AgentId, SandboxId};
use mongodb::{
    bson::{doc, Document},
    options::ReadConcern,
    ClientSession,
};
use sha2::{Digest, Sha256};

use crate::agent_commands::{lane_records, records};
use crate::sandbox_transactions::ApplyError;
use crate::worktrees::read_worktree;
use crate::CoreStore;

pub mod rules;
use rules::{
    reopen_command_row, reopen_lane_complete, stored_lane, ReopenCommand, ReopenCommandRow,
};

/// The orders of the retained commands by Agent, and one digest over all of them.
struct CommandInventory {
    orders: BTreeMap<AgentId, BTreeSet<u64>>,
    sha256: String,
}

// formal: no decision — Name the refusal of an inventory that cannot be bound.
fn refused(message: &'static str) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::InvalidTransaction(message))
}

// formal: blocked — Report a driver error as an unavailable store. | MongoDB driver error | One target for each error. | reopen_snapshot::a_sandbox_is_read_at_one_snapshot
fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

impl CoreStore {
    // formal: blocked — Open one snapshot and read the Sandbox row in it. | MongoDB driver | A Sandbox without a row is not found. | reopen_snapshot::a_sandbox_is_read_at_one_snapshot
    pub async fn sandbox_at_snapshot(
        &self,
        id: &SandboxId,
    ) -> Result<(ClientSession, Document), SandboxStoreError> {
        let sandboxes = self.sandboxes();
        let mut session = sandboxes
            .client()
            .start_session()
            .snapshot(true)
            .await
            .map_err(unavailable)?;
        let row = sandboxes
            .find_one(doc! { "_id": id.as_str() })
            .read_concern(ReadConcern::snapshot())
            .session(&mut session)
            .await
            .map_err(unavailable)?
            .ok_or(SandboxStoreError::NotFound)?;
        Ok((session, row))
    }

    /// The caller has read `original` and has checked its events in the same transaction.
    // formal: blocked — Add the worktrees, the command lanes and the command digest to a recovery snapshot. | MongoDB driver | The commands and the lanes have their own rules. | reopen_snapshot::a_reopening_binds_every_worktree_command_and_lane
    pub async fn complete_reopen_snapshot(
        &self,
        id: &SandboxId,
        original: SandboxUnpublishedRecoverySnapshot,
        event_seq: u64,
        history_state_sha256: String,
        session: &mut ClientSession,
    ) -> Result<RetainedReopenSnapshot, ApplyError> {
        let worktrees = self.reopen_worktrees(id, session).await?;
        let mut commands = self.reopen_commands(&original.agents, session).await?;
        let mut command_lanes = Vec::new();
        for agent in &original.agents {
            let orders = commands.orders.remove(&agent.id).unwrap_or_default();
            let lane = self.reopen_lane(&agent.id, orders, session).await?;
            command_lanes.push((agent.id.clone(), lane));
        }
        Ok(RetainedReopenSnapshot {
            retained: RetainedRecoverySnapshot {
                sandbox: original.sandbox,
                agents: original.agents,
                workspaces: original.workspaces,
            },
            worktrees,
            event_seq,
            history_state_sha256,
            command_state_sha256: commands.sha256,
            command_lanes,
        })
    }

    /// One row more than a Sandbox may have is read, so that the validation of the snapshot sees it.
    // formal: blocked — Read the worktrees of the Sandbox in the order of their identity. | MongoDB driver | No choice here. A row that cannot be read ends the snapshot. | reopen_snapshot::a_reopening_binds_every_worktree_command_and_lane
    async fn reopen_worktrees(
        &self,
        id: &SandboxId,
        session: &mut ClientSession,
    ) -> Result<Vec<Worktree>, ApplyError> {
        let mut cursor = self
            .worktree_rows()
            .find(doc! { "sandbox_id": id.as_str() })
            .sort(doc! { "_id": 1 })
            .limit(17)
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
        let mut rows = cursor.stream(&mut *session);
        let mut worktrees = Vec::new();
        while let Some(row) = rows.try_next().await.map_err(ApplyError::Driver)? {
            worktrees.push(read_worktree(&row).map_err(ApplyError::Domain)?);
        }
        Ok(worktrees)
    }

    // formal: core — Bind every retained command of the Agents, or refuse the first one that is not idle. | MongoDB driver and BTreeSet | One row more than the limit is read, so a larger inventory is refused and never cut. | sandbox_storage::reopen_snapshot::rules::reopen_command_row
    async fn reopen_commands(
        &self,
        agents: &[Agent],
        session: &mut ClientSession,
    ) -> Result<CommandInventory, ApplyError> {
        let ids: Vec<_> = agents.iter().map(|agent| agent.id.as_str()).collect();
        let mut cursor = self
            .command_rows()
            .find(doc! { "agent_id": { "$in": ids } })
            .sort(doc! { "_id": 1 })
            .limit(4097)
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
        let mut rows = cursor.stream(&mut *session);
        let mut orders = BTreeMap::<_, BTreeSet<_>>::new();
        let (mut digest, mut counted) = (Sha256::new(), 0);
        while let Some(row) = rows.try_next().await.map_err(ApplyError::Driver)? {
            counted += 1;
            let command =
                records::read(&row).map_err(|_| refused("recovery command is invalid"))?;
            let agent = command.receipt.envelope.agent_id.clone();
            let of_agent = orders.entry(agent).or_default();
            let row = ReopenCommand {
                counted,
                ended: command.status.is_terminal(),
                leased: command.work.lease.is_some(),
                new_order: of_agent.insert(command.receipt.agent_order),
            };
            match reopen_command_row(row) {
                ReopenCommandRow::Bound => bind_command(&mut digest, &command)?,
                ReopenCommandRow::NotIdle => {
                    return Err(refused("recovery command inventory is not idle"))
                }
                ReopenCommandRow::Duplicate => {
                    return Err(refused("recovery command order is duplicated"))
                }
            }
        }
        Ok(CommandInventory {
            orders,
            sha256: format!("{:x}", digest.finalize()),
        })
    }

    // formal: core — Bind the lane of an Agent only when its commands are complete. | BTreeSet | The set gives the orders in rising order. | sandbox_storage::reopen_snapshot::rules::reopen_lane_complete
    async fn reopen_lane(
        &self,
        agent: &AgentId,
        orders: BTreeSet<u64>,
        session: &mut ClientSession,
    ) -> Result<CommandLane, ApplyError> {
        let lane = self.stored_command_lane(agent, session).await?;
        let orders: Vec<u64> = orders.into_iter().collect();
        if !reopen_lane_complete(lane.last_order, &orders) {
            return Err(refused("recovery command inventory is incomplete"));
        }
        Ok(lane)
    }

    // formal: core — Read the command lane of an Agent. | MongoDB driver | An Agent that never had a command has no row. Its lane has no order, the first fence and no lease. | sandbox_storage::reopen_snapshot::rules::stored_lane
    async fn stored_command_lane(
        &self,
        agent: &AgentId,
        session: &mut ClientSession,
    ) -> Result<CommandLane, ApplyError> {
        let row = self
            .command_lanes()
            .find_one(doc! { "_id": agent.as_str() })
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
        let stored = row.map(|row| lane_records::read(&row, agent.as_str()));
        stored_lane(stored, CommandLane::default())
            .map_err(|_| refused("recovery command lane is invalid"))
    }
}

/// `queued_input` is a versioned sidecar that the ordinary record encoding leaves out.
/// It is part of the retained command, so the digest covers it.
// formal: blocked — Add the length and the bytes of one command to the digest. | serde_json and SHA-256 | No choice here. A command that cannot be encoded is refused. | reopen_snapshot::a_reopening_binds_every_worktree_command_and_lane
fn bind_command(digest: &mut Sha256, command: &AdmittedAgentCommand) -> Result<(), ApplyError> {
    let bytes = serde_json::to_vec(&(command, &command.queued_input))
        .map_err(|_| refused("recovery command cannot be encoded"))?;
    digest.update((bytes.len() as u64).to_be_bytes());
    digest.update(bytes);
    Ok(())
}
