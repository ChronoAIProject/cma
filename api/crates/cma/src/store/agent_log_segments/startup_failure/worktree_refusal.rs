use layer2_core::sandbox::{worktree_add_cleanup_debt, TypedFailure, Worktree, WorktreeStatus};

use super::*;

impl Failure<'_> {
    pub(super) fn validate_proof(&self, reservation: &Document) -> Result<(), ApplyError> {
        match self.proof {
            StartupRollbackProof::Purged(proof) => {
                let QuiescenceEvidence::AgentSlot {
                    authority_fence, ..
                } = proof.observation()
                else {
                    return Err(invalid("Missing Agent slot Purge proof"));
                };
                if reservation.get_i64("authority_fence").ok()
                    != i64::try_from(*authority_fence).ok()
                {
                    return Err(invalid("Purge proof does not match reservation"));
                }
            }
            StartupRollbackProof::Worktree(refusal)
                if !refusal.observed_on_purge && self.cause != RollbackCause::EffectRefused =>
            {
                return Err(invalid(
                    "Agent checkout refusal requires EffectRefused rollback",
                ));
            }
            StartupRollbackProof::Worktree(_) => {}
        }
        Ok(())
    }

    pub(super) fn bind_terminal_proof(
        &self,
        row: &Document,
        reservation: &mut Document,
        filter: &mut Document,
    ) -> Result<bool, ApplyError> {
        use cma_core_store::operation_rules::startup_failure_rules::{
            startup_terminal_proof_write, TerminalProofSource, TerminalProofWrite,
        };

        let stored_purge = row.get("startup_purge_reservation");
        let purge = stored_purge.map(|value| value.as_document() == Some(&*reservation));
        let stored_checkout = row.get(WORKTREE_REFUSAL);
        let (source, checkout) = match self.proof {
            StartupRollbackProof::Purged(_) => {
                (TerminalProofSource::Purged, stored_checkout.map(|_| false))
            }
            StartupRollbackProof::Worktree(refusal) => {
                let marker = serialize_to_bson(refusal).map_err(invalid)?;
                if refusal.observed_on_purge {
                    (
                        TerminalProofSource::CheckoutObservedOnPurge(marker),
                        stored_checkout.map(|_| false),
                    )
                } else {
                    let checkout = stored_checkout.map(|stored| *stored == marker);
                    (TerminalProofSource::RetainedCheckout(marker), checkout)
                }
            }
        };
        match startup_terminal_proof_write(source, purge, checkout) {
            TerminalProofWrite::GuardPurge => {
                filter.insert("startup_purge_reservation", &*reservation);
            }
            TerminalProofWrite::GuardPurgeAndKeepCheckout(marker) => {
                filter.insert("startup_purge_reservation", &*reservation);
                reservation.insert(WORKTREE_REFUSAL, marker);
            }
            TerminalProofWrite::GuardRetainedCheckout(marker) => {
                filter.insert(WORKTREE_REFUSAL, marker);
            }
            TerminalProofWrite::Refuse => return Ok(false),
        }
        Ok(true)
    }

    pub(super) fn purge_proof(&self) -> Result<Bson, ApplyError> {
        match self.proof {
            StartupRollbackProof::Purged(proof) => {
                serialize_to_bson(proof.observation()).map_err(invalid)
            }
            StartupRollbackProof::Worktree(_) => Ok(Bson::Null),
        }
    }

    pub(super) fn project_reason(
        &self,
        agent: &mut Agent,
        worktree: &mut Worktree,
        reservation: &Document,
    ) -> Result<TypedFailure, ApplyError> {
        match self.proof {
            StartupRollbackProof::Purged(_) => {
                if let Some(first) = &mut agent.conversation.first_message {
                    first
                        .fail_startup(self.appended_at.clone())
                        .map_err(invalid)?;
                }
                worktree
                    .remove_abandoned_agent_worktree()
                    .and_then(|()| worktree.transition(WorktreeStatus::Removed))
                    .map_err(invalid)?;
                projection::classification::startup_failure(self.cause, reservation)
            }
            StartupRollbackProof::Worktree(refusal) => {
                if reservation.get(WORKTREE_REFUSAL)
                    != Some(&serialize_to_bson(refusal).map_err(invalid)?)
                    || reservation.get_str("open_payload_sha256").ok()
                        != Some(refusal.request_sha256.as_str())
                    || reservation.contains_key(SKILL_FAILURE)
                    || !agent.work.cleanup_debt.is_empty()
                    || !agent.work.receipts.is_empty()
                    || agent.ready_at.is_some()
                    || agent.conversation.conversation_id.is_some()
                    || agent.conversation.runtime_generation.is_some()
                {
                    return Err(invalid(
                        "Agent checkout refusal disagrees with its original Open",
                    ));
                }
                agent.work.cleanup_debt.push(worktree_add_cleanup_debt(
                    &self.rollback.claim.workspace,
                    worktree,
                ));
                worktree
                    .transition(WorktreeStatus::Failed)
                    .map_err(invalid)?;
                Ok(refusal.failure())
            }
        }
    }

    pub(super) fn retains_command(&self) -> bool {
        matches!(self.proof, StartupRollbackProof::Worktree(_))
            && matches!(
                self.rollback.claim.agent.origin,
                layer2_core::sandbox::AgentOrigin::Manual
                    | layer2_core::sandbox::AgentOrigin::WorkspaceProfile { .. }
            )
    }

    pub(super) async fn check_startup_command(
        &self,
        store: &MongoSandboxStore,
        scope: &mut TransactionScope<'_>,
        row: &Document,
        agent: &Agent,
    ) -> Result<(), ApplyError> {
        use crate::store::agent_log_segments::admission::first_message::command_witness;

        let claim = self.rollback.claim;
        let durable = command_witness(store, row, agent, scope.session()).await?;
        if durable.receipt != claim.first_command
            || durable.hold != claim.first_command_hold
            || (self.retains_command() && durable.receipt.is_some() && !durable.pending)
        {
            return Err(SandboxStoreError::Conflict.into());
        }
        Ok(())
    }

    pub(super) async fn settle_command(
        &self,
        store: &MongoSandboxStore,
        scope: &mut TransactionScope<'_>,
        fence: u64,
        projection: &FailedProjection,
    ) -> Result<(), ApplyError> {
        let claim = self.rollback.claim;
        if let Some(command) = &claim.first_command {
            if !self.retains_command() {
                store
                    .settle_startup_failure(
                        scope.session(),
                        fence,
                        command,
                        claim.first_command_hold.as_deref(),
                        &projection.command_failure,
                    )
                    .await
                    .map_err(ApplyError::command)?;
            }
        } else if claim.first_command_hold.is_some() {
            return Err(SandboxStoreError::InvalidTransaction(
                "Startup hold has no original command",
            )
            .into());
        }
        Ok(())
    }
}

/// Older rollback writers committed the command failure and purge receipt but
/// left the embedded first input queued. Use only the completed receipt for
/// this Agent; a checkout refusal can still resume with its original input.
pub(in crate::store) fn hydrate_purged_first_message(row: &Document, agent: &mut Agent) {
    use layer2_core::sandbox::FirstMessageDelivery;
    let Some(mut first) = agent
        .conversation
        .first_message
        .as_ref()
        .filter(|first| {
            agent.status == AgentStatus::Failed && first.state == FirstMessageDelivery::Queued
        })
        .cloned()
    else {
        return;
    };
    if let Some(at) = confirmed_purge_time(row, agent) {
        if first.fail_startup(at).is_ok() {
            agent.conversation.first_message = Some(first);
        }
    }
}

fn confirmed_purge_time(row: &Document, agent: &Agent) -> Option<String> {
    use layer2_core::sandbox::agent_io::{CommandFailure, CommandFailureCode};
    use layer2_core::sandbox::{AgentLogEntry, AgentLogKind, SandboxEventKind};
    use mongodb::bson::deserialize_from_bson;
    let receipt = row.get_document(WITNESS).ok()?;
    let settled = row.get_document(SETTLED_OPERATION).ok()?;
    let reservation = receipt.get_document("reservation").ok()?;
    let purge = receipt.get_document("purge_proof").ok()?;
    let observed = purge.get_document("authority").ok()?;
    let receiver: layer3_adapter::wire::v4::MutationProvenance =
        deserialize_from_bson(reservation.get("open_receiver")?.clone()).ok()?;
    let runtime_id = reservation.get_str("runtime_id").ok()?;
    let epoch = reservation.get_i64("receiver_epoch").ok()?;
    let operation_id = settled.get_str("operation_id").ok()?;
    let keys = layer2_core::DeterministicKeyTree::new(
        agent.id.as_str(),
        operation_id,
        receiver.originating_fence,
    );
    let action = keys.supervisor_operation_key("rollback.fence_agent_slot");
    let authority = crate::store::agent_control_lineage::settled_startup_authority(
        row,
        agent.operation_fence(),
    )
    .ok()??;
    let log: AgentLogEntry = deserialize_from_bson(receipt.get("agent_log")?.clone()).ok()?;
    let event: SandboxEvent = deserialize_from_bson(receipt.get("sandbox_event")?.clone()).ok()?;
    let failure: CommandFailure =
        deserialize_from_bson(receipt.get("command_failure")?.clone()).ok()?;
    let from = AgentStatus::Starting;
    let to = AgentStatus::Failed;
    let generation = u64::try_from(settled.get_i64("observation_generation").ok()?).ok()?;
    (receipt.get_document(SETTLED_OPERATION).ok()? == settled
        && !operation_id.is_empty()
        && generation > 0
        && generation <= agent.revision
        && authority == agent.operation_fence().checked_add(1)?
        && receiver.originating_fence > 0
        && receiver.originating_fence <= agent.operation_fence()
        && reservation.get_i64("originating_fence").ok()?
            == i64::try_from(receiver.originating_fence).ok()?
        && receiver.runtime.sandbox_id == agent.sandbox_id.as_str()
        && receiver.workspace_id.as_deref() == Some(agent.workspace_id.as_str())
        && !receiver.runtime.home_identity.is_empty()
        && !receiver.runtime.boot_id.is_empty()
        && purge.get_str("boot_id").ok()? == receiver.runtime.boot_id
        && !runtime_id.is_empty()
        && purge.get_str("runtime_id").ok()? == runtime_id
        && receiver.runtime.generation > 0
        && observed.get_i64("runtime_generation").ok()?
            == i64::try_from(receiver.runtime.generation).ok()?
        && epoch > 0
        && observed.get_i64("owner_epoch").ok()? == epoch
        && !observed.get_str("owner_member").ok()?.is_empty()
        && observed.get_str("action_key").ok()? == action.as_str()
        && reservation.get_str("action_key").ok()? == action.as_str()
        && purge.get_i64("authority_fence").ok()? == i64::try_from(authority).ok()?
        && purge.get_str("kind").ok()? == "agent_slot"
        && reservation.get_str("slot").ok()? == agent.id.as_str()
        && purge.get_str("slot").ok()? == agent.id.as_str()
        && purge.get_i64("surviving_processes").ok()? == 0
        && log.agent_id == agent.id
        && log.seq > 0
        && log.seq <= agent.conversation.last_seq
        && log.kind == (AgentLogKind::StatusChanged { from, to })
        && event.sandbox_id == agent.sandbox_id
        && event.seq > 0
        && event.kind
            == (SandboxEventKind::AgentStatusChanged {
                agent_id: agent.id.clone(),
                from,
                to,
            })
        && failure.code == CommandFailureCode::AgentUnavailable
        && log.appended_at == failure.at
        && event.appended_at == failure.at)
        .then_some(failure.at)
}
