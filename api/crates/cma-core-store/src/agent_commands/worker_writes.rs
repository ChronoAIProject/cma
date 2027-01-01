//! Claims, lease changes and guarded command writes on the worker's transaction.

use std::future::Future;

use layer2_core::{
    ids::{AgentCommandId, AgentId},
    sandbox::{
        agent_io::{
            command_ready_for_claim, AdmittedAgentCommand, AgentCommand, CommandAuthorizationAudit,
            CommandClaim, CommandClaimRequest, CommandFailureCode, CommandLane, CommandLedgerError,
            InterruptBindReject,
        },
        Agent,
    },
    seconds_from_rfc3339,
};
use mongodb::{
    bson::{doc, Document},
    options::{InsertOneModel, WriteModel},
    results::VerboseBulkWriteResult,
    ClientSession, Collection,
};

use super::{ended_interrupt::rules::keeps_lease, records, ApplyError};
use crate::{
    sandbox_storage::agent_records::{read_agent, AgentRowRepairs},
    work_lease_update::{with_fence, OWN_RUNTIME_VERSIONS},
    work_publication::for_collection,
    work_schema::envelope::versions,
    worktrees::rules::cas_matched_one,
    CoreStore,
};

#[doc(hidden)]
pub mod rules;

use rules::{
    claims_observed_interrupt, interrupt_batch, lease_write, next_claimable, parent_fence,
    selects_observed, BatchRefusal, ClaimChange, CommandPosition, LeaseWrite, ParentFence,
    QueuedRow,
};

/// Steps of a command write whose owners are outside this crate. Every one
/// runs on the caller's transaction.
pub trait CommandWriteEffects: Sync {
    fn agent_row_repairs(&self) -> AgentRowRepairs;

    /// Release the model reservation of a settled command that never ran.
    fn release_unexecuted<'a>(
        &'a self,
        command: &'a AdmittedAgentCommand,
        session: &'a mut ClientSession,
    ) -> impl Future<Output = Result<(), ApplyError>> + Send + 'a;

    /// `None` reports that the server has no ordered write across collections.
    fn ordered_writes<'a>(
        &'a self,
        models: Vec<WriteModel>,
        session: &'a mut ClientSession,
    ) -> impl Future<Output = Result<Option<VerboseBulkWriteResult>, mongodb::error::Error>> + Send + 'a;

    fn audit_rows(&self) -> &Collection<Document>;

    fn audit_document(
        &self,
        audit: &CommandAuthorizationAudit,
    ) -> Result<Document, CommandLedgerError>;
}

/// What the holder of a live claim does with it.
pub enum HeldClaim<'a> {
    Renew { expires_at: &'a str },
    Release,
    Reject { code: CommandFailureCode },
}

impl CoreStore {
    // formal: core — Change the lease of a held claim under its command revision and its parent fence. | MongoDB driver and command ledger | Load the exact claim, apply the lease write to the command and its lane, fence the parent and write both rows. Every refusal is passed forward in this order. | agent_commands::worker_writes::rules::lease_write
    pub async fn change_held_claim(
        &self,
        effects: &impl CommandWriteEffects,
        claim: &CommandClaim,
        now: &str,
        change: HeldClaim<'_>,
        session: &mut ClientSession,
    ) -> Result<AdmittedAgentCommand, ApplyError> {
        let (mut command, mut lane, _) = self.load_claimed_command(claim, now, session).await?;
        let revision = command.revision;
        let change = match change {
            HeldClaim::Renew { expires_at } => ClaimChange::Renew {
                expires_at,
                expiry: seconds_from_rfc3339(expires_at),
                retained: command
                    .work
                    .lease
                    .as_ref()
                    .and_then(|lease| seconds_from_rfc3339(&lease.expires_at)),
            },
            HeldClaim::Release => ClaimChange::Release,
            HeldClaim::Reject { code } => {
                command.reject_before_dispatch(claim, code, now.to_owned())?;
                ClaimChange::Reject
            }
        };
        match lease_write(change).ok_or(CommandLedgerError::Invalid)? {
            LeaseWrite::Extend(expires_at) => {
                for lease in [&mut command.work.lease, &mut lane.lease] {
                    if let Some(lease) = lease {
                        lease.expires_at = expires_at.to_owned();
                    }
                }
            }
            LeaseWrite::Clear => {
                command.work.lease = None;
                lane.lease = None;
            }
        }
        command.revision = revision.checked_add(1).ok_or(CommandLedgerError::Corrupt)?;
        let agent = self
            .load_command_agent(effects.agent_row_repairs(), &claim.agent_id, session)
            .await?;
        if !self.fence_command_parent(agent.as_ref(), session).await? {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        self.write_command_and_lane(effects, &command, revision, &lane, session)
            .await?;
        Ok(command)
    }

    // formal: core — Load the command and lane of one claim and require that both still hold it. | MongoDB driver and command ledger | Read both rows on the supplied session and report the first refusal of the lane, then of the command. | agent_commands::ended_interrupt::rules::keeps_lease
    pub async fn load_claimed_command(
        &self,
        claim: &CommandClaim,
        now: &str,
        session: &mut ClientSession,
    ) -> Result<(AdmittedAgentCommand, CommandLane, Document), ApplyError> {
        let (lane, row) = self
            .read_claim_lane_and_command_in_session(&claim.agent_id, &claim.command_id, session)
            .await?
            .ok_or_else(|| {
                InterruptBindReject::LaneClaim.record();
                CommandLedgerError::StaleClaim
            })?;
        lane.require_claim(claim, now)
            .inspect_err(|_| InterruptBindReject::LaneClaim.record())?;
        let row = row.ok_or_else(|| {
            InterruptBindReject::CommandClaim.record();
            CommandLedgerError::StaleClaim
        })?;
        let command = records::read(&row)?;
        command
            .require_claim(claim, now)
            .inspect_err(|_| InterruptBindReject::CommandClaim.record())?;
        if !keeps_lease(
            lane.lease.as_ref(),
            command.work.lease.as_ref(),
            PartialEq::eq,
        ) {
            return Err(CommandLedgerError::Corrupt.into());
        }
        Ok((command, lane, row))
    }

    // formal: core — Claim the next command of a free lane, or only the observed one, under the parent fence. | MongoDB driver and command ledger | A live lane, an empty selection and a lane that refuses the claim give no claim; each no is passed forward. Also decided by agent_commands::worker_writes::rules::next_claimable. | agent_commands::worker_writes::rules::selects_observed
    pub async fn claim_next_command_in_session(
        &self,
        effects: &impl CommandWriteEffects,
        request: &CommandClaimRequest,
        observed: Option<&(AgentCommandId, u64)>,
        session: &mut ClientSession,
    ) -> Result<Option<AdmittedAgentCommand>, ApplyError> {
        let Some((mut lane, agent)) = self
            .read_claim_lane_and_agent_in_session(&request.agent_id, session)
            .await?
        else {
            return Ok(None);
        };
        if lane
            .lease
            .as_ref()
            .is_some_and(|lease| lease.live_at(&request.now))
        {
            return Ok(None);
        }
        let agent = agent
            .as_ref()
            .map(|row| read_agent(row, effects.agent_row_repairs()))
            .transpose()
            .map_err(|_| CommandLedgerError::Corrupt)?;
        let ordered = self
            .read_claim_candidates_in_session(&request.agent_id, session)
            .await?;
        let Some((mut command, _)) = select_ready(ordered, agent.as_ref(), &request.now) else {
            return Ok(None);
        };
        if !selects_observed(
            observed.map(|(id, revision)| CommandPosition {
                id: id.as_str(),
                revision: *revision,
            }),
            CommandPosition {
                id: command.receipt.envelope.command_id.as_str(),
                revision: command.revision,
            },
        ) {
            return Ok(None);
        }
        let revision = command.revision;
        if !lane.claim(&mut command, request)? {
            return Ok(None);
        }
        if !self.fence_command_parent(agent.as_ref(), session).await? {
            // An empty selection permits queued preparation in the worker.
            return Err(CommandLedgerError::StaleClaim.into());
        }
        self.write_command_and_lane(effects, &command, revision, &lane, session)
            .await?;
        Ok(Some(command))
    }

    // formal: core — Claim inline only the unchanged Interrupt that its dispatcher observed. | MongoDB driver and command ledger | Select from the current queue, then take the lane and require the proposed claim; each refusal is passed forward. Also decided by agent_commands::worker_writes::rules::next_claimable. | agent_commands::worker_writes::rules::claims_observed_interrupt
    pub async fn claim_observed_interrupt(
        &self,
        agent: &Agent,
        proposed: &CommandClaim,
        observed: &AdmittedAgentCommand,
        session: &mut ClientSession,
    ) -> Result<(AdmittedAgentCommand, CommandLane, Document), ApplyError> {
        let (mut lane, ordered) = self
            .read_interrupt_claim_queue_in_session(&agent.id, session)
            .await?;
        let (mut command, row) = select_ready(ordered, Some(agent), &layer2_core::now_rfc3339())
            .ok_or(CommandLedgerError::StaleClaim)?;
        let request = CommandClaimRequest {
            agent_id: agent.id.clone(),
            holder: proposed.holder.clone(),
            now: layer2_core::now_rfc3339(),
            expires_at: observed.queue_deadline.clone(),
        };
        if !claims_observed_interrupt(
            &command,
            observed,
            PartialEq::eq,
            matches!(command.receipt.envelope.command, AgentCommand::Interrupt),
            command.queue_expired(&request.now),
        ) {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        if !lane.claim(&mut command, &request)? {
            return Err(CommandLedgerError::StaleClaim.into());
        }
        lane.require_claim(proposed, &request.now)?;
        Ok((command, lane, row))
    }

    // formal: no decision — Read one Agent on the supplied session; a missing row stays absent and an unreadable one is corruption.
    pub async fn load_command_agent(
        &self,
        repairs: AgentRowRepairs,
        id: &AgentId,
        session: &mut ClientSession,
    ) -> Result<Option<Agent>, ApplyError> {
        self.agents()
            .find_one(doc! { "_id": id.as_str() })
            .session(session)
            .await?
            .as_ref()
            .map(|row| read_agent(row, repairs))
            .transpose()
            .map_err(|_| CommandLedgerError::Corrupt.into())
    }

    /// An orphan command remains claimable for terminal refusal.
    // formal: core — Hold the parent of a command, and let a command without a parent go on. | MongoDB driver | Write the fence first and look for the parent only after a fence without a match. | agent_commands::worker_writes::rules::parent_fence
    pub async fn fence_command_parent(
        &self,
        agent: Option<&Agent>,
        session: &mut ClientSession,
    ) -> Result<bool, ApplyError> {
        let Some(agent) = agent else {
            return Ok(parent_fence(false, None, None) == ParentFence::Held);
        };
        let (mut matched, mut parent) = (None, None);
        loop {
            match parent_fence(true, matched, parent) {
                ParentFence::Write => {
                    matched = Some(self.write_parent_fence(agent, session).await?);
                }
                ParentFence::Find => {
                    let row = self
                        .sandboxes()
                        .find_one(doc! { "_id": agent.sandbox_id.as_str() })
                        .projection(doc! { "_id": 1 })
                        .session(&mut *session)
                        .await?;
                    parent = Some(row.is_some());
                }
                ParentFence::Held => return Ok(true),
                ParentFence::Lost => return Ok(false),
            }
        }
    }

    // formal: core — Fence the present parent of an Agent; a missing parent is a lost fence. | worktrees::rules::cas_matched_one
    pub async fn fence_present_parent(
        &self,
        agent: &Agent,
        session: &mut ClientSession,
    ) -> Result<bool, ApplyError> {
        Ok(cas_matched_one(
            self.write_parent_fence(agent, session).await?,
        ))
    }

    // formal: no decision — Increment the worker fence of the Agent's own Sandbox row and report its matched count.
    async fn write_parent_fence(
        &self,
        agent: &Agent,
        session: &mut ClientSession,
    ) -> Result<u64, ApplyError> {
        let updated = with_fence(
            &self.sandboxes(),
            doc! {
                "_id": agent.sandbox_id.as_str(),
                "document_schema_version": versions(),
                "owner": agent.owner.as_str(),
                "record.owner": agent.owner.as_str(),
            },
            None,
            "agent_command_worker_fence",
            session,
            OWN_RUNTIME_VERSIONS,
            for_collection,
        )
        .await?;
        Ok(updated.matched_count)
    }

    /// The pending Stop has a dispatch, so it cannot release an unexecuted budget.
    /// A matched-count failure must abort the whole transaction, including the audit.
    // formal: core — Write the dispatched Stop, its lane and its audit in one ordered batch, or one after the other on a server without it. | MongoDB driver and command ledger | Report the command, the lane and the audit acknowledgment of the batch. | agent_commands::worker_writes::rules::interrupt_batch
    pub async fn write_interrupt_dispatch(
        &self,
        effects: &impl CommandWriteEffects,
        command: &AdmittedAgentCommand,
        expected_revision: u64,
        lane: &CommandLane,
        audit: &CommandAuthorizationAudit,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        let models = vec![
            self.command_row_update(command, expected_revision)?.into(),
            self.command_lane_update(command, lane)?.into(),
            InsertOneModel::builder()
                .namespace(effects.audit_rows().namespace())
                .document(effects.audit_document(audit)?)
                .build()
                .into(),
        ];
        let Some(result) = effects.ordered_writes(models, session).await? else {
            self.write_command_and_lane(effects, command, expected_revision, lane, session)
                .await?;
            effects
                .audit_rows()
                .insert_one(effects.audit_document(audit)?)
                .session(session)
                .await?;
            return Ok(());
        };
        let matched = |index: usize| {
            result
                .update_results
                .get(&index)
                .map(|update| update.matched_count)
        };
        interrupt_batch(
            matched(0),
            matched(1),
            result.insert_results.contains_key(&2),
        )
        .map_err(|refusal| match refusal {
            BatchRefusal::Conflict => CommandLedgerError::Conflict,
            BatchRefusal::Corrupt => CommandLedgerError::Corrupt,
        })?;
        Ok(())
    }

    // formal: no decision — Write the command, then its lane, and keep the first error.
    pub async fn write_command_and_lane(
        &self,
        effects: &impl CommandWriteEffects,
        command: &AdmittedAgentCommand,
        expected_revision: u64,
        lane: &CommandLane,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        self.write_released_command(effects, command, expected_revision, session)
            .await?;
        self.write_command_lane_in_session(command, lane, session)
            .await
    }

    // formal: no decision — Release an unused reservation, then write the command at its expected revision, and keep the first error.
    pub async fn write_released_command(
        &self,
        effects: &impl CommandWriteEffects,
        command: &AdmittedAgentCommand,
        expected_revision: u64,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        effects.release_unexecuted(command, session).await?;
        self.write_command_row_in_session(command, expected_revision, session)
            .await
    }
}

// formal: core — Order the queue by its priority key and take the row that the rule selects. | command ledger | Observe the restart, message order and readiness of every row. | agent_commands::worker_writes::rules::next_claimable
fn select_ready(
    mut ordered: Vec<(AdmittedAgentCommand, Document)>,
    agent: Option<&Agent>,
    now: &str,
) -> Option<(AdmittedAgentCommand, Document)> {
    // The priority key already includes the durable agent order.
    ordered.sort_by_key(|(command, _)| command.queue_priority());
    let rows: Vec<_> = ordered
        .iter()
        .map(|(command, _)| QueuedRow {
            before_restart: agent.is_some_and(|agent| command.predates_owner_restart(agent)),
            holds_messages: command.holds_message_order(now),
            message: matches!(
                command.receipt.envelope.command,
                AgentCommand::Message { .. }
            ),
            ready: command_ready_for_claim(command, agent, now),
        })
        .collect();
    next_claimable(&rows).map(|index| ordered.swap_remove(index))
}
