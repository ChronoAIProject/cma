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
        match self.proof {
            StartupRollbackProof::Purged(_) => {
                if row.get_document("startup_purge_reservation").ok() != Some(reservation)
                    || row.contains_key(WORKTREE_REFUSAL)
                {
                    return Ok(false);
                }
                filter.insert("startup_purge_reservation", &*reservation);
            }
            StartupRollbackProof::Worktree(refusal) => {
                let marker = serialize_to_bson(refusal).map_err(invalid)?;
                if refusal.observed_on_purge {
                    if row.get_document("startup_purge_reservation").ok() != Some(reservation)
                        || row.contains_key(WORKTREE_REFUSAL)
                    {
                        return Ok(false);
                    }
                    filter.insert("startup_purge_reservation", &*reservation);
                    reservation.insert(WORKTREE_REFUSAL, marker);
                    return Ok(true);
                }
                if row.get(WORKTREE_REFUSAL) != Some(&marker)
                    || row.contains_key("startup_purge_reservation")
                {
                    return Ok(false);
                }
                filter.insert(WORKTREE_REFUSAL, marker);
            }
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
