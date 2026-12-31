//! The proof that ends a failed startup, and what it leaves of the checkout and the first command.
use cma_operation_runner::fenced_timeout::{
    OperationContext, QuiescenceEvidence, QuiescenceProof, RollbackCause, RollbackConfirmation,
};
use layer2_core::sandbox::{
    agent_io::CommandFailure, store::SandboxStoreError, worktree_add_cleanup_debt, Agent,
    AgentOrigin, TypedFailure, Worktree, WorktreeStatus,
};
use mongodb::bson::{serialize_to_bson, Bson, Document};

use super::{
    application::{FailCommand, ReadCommand},
    claim::StartupCustody,
    projection::classification::{invalid, startup_failure, ApplyError},
};
use crate::{
    agent_log_segments::transaction_scope::TransactionScope,
    startup_open::{StartupWorktreeRefusal, SKILL_FAILURE, WORKTREE_REFUSAL},
};

#[doc(hidden)]
pub mod rules;
use rules::{
    bound_evidence, command_end, command_unchanged, command_waits, proof_refusal,
    refused_open_fits, BoundEvidence, CommandEnd, EndedReceiver, FirstCommand, ProofRefusal,
    RefusedOpen, StartOrigin, StoredEvidence, StoredReservation,
};

const PURGE_RESERVATION: &str = "startup_purge_reservation";

pub enum StartupRollbackProof {
    Purged(QuiescenceProof),
    Worktree(StartupWorktreeRefusal),
}

impl RollbackConfirmation for StartupRollbackProof {
    // formal: blocked — Return the answer of the held proof. | Operation runner proof | No choice here. Each proof matches the operation by its own rule. | agent_startup_refusal::each_proof_answers_for_its_own_operation
    fn matches(&self, context: &OperationContext) -> bool {
        match self {
            Self::Purged(proof) => proof.matches(context),
            Self::Worktree(refusal) => refusal.matches_open(&context.lease, context.resource_id()),
        }
    }
}

impl StartupRollbackProof {
    // formal: blocked — Name the kind of the held proof and its fence. | Operation runner evidence | Only evidence of an Agent slot names a fence. | agent_startup_refusal::a_proof_counts_only_for_its_reservation_and_cause
    fn ended(&self) -> EndedReceiver {
        match self {
            Self::Purged(proof) => EndedReceiver::Purged {
                fence: match proof.observation() {
                    QuiescenceEvidence::AgentSlot {
                        authority_fence, ..
                    } => Some(*authority_fence),
                    _ => None,
                },
            },
            Self::Worktree(refusal) => EndedReceiver::Checkout {
                on_purge: refusal.observed_on_purge,
            },
        }
    }
}

/// One startup that its operation ends as failed.
pub struct FailedStartup<'a> {
    pub rollback: StartupCustody<'a>,
    pub proof: &'a StartupRollbackProof,
    pub cause: RollbackCause,
    pub appended_at: String,
}

impl FailedStartup<'_> {
    // formal: core — Refuse a proof that belongs to another reservation or cause. | Operation runner evidence and BSON | Each refusal keeps its own text. | agent_log_segments::startup_failure::worktree_refusal::rules::proof_refusal
    pub fn validate_proof(&self, reservation: &Document) -> Result<(), ApplyError> {
        let reserved = reservation.get_i64("authority_fence").ok();
        match proof_refusal(self.proof.ended(), reserved, self.cause) {
            None => Ok(()),
            Some(ProofRefusal::NotAnAgentSlot) => Err(invalid("Missing Agent slot Purge proof")),
            Some(ProofRefusal::OtherReservation) => {
                Err(invalid("Purge proof does not match reservation"))
            }
            Some(ProofRefusal::OtherCause) => Err(invalid(
                "Agent checkout refusal requires EffectRefused rollback",
            )),
        }
    }

    // formal: core — Bind the final write to the stored evidence of this proof. | BSON | The filter keeps the reservation as stored, and a checkout refused at the Purge is recorded beside it. | agent_log_segments::startup_failure::worktree_refusal::rules::bound_evidence
    pub fn bind_terminal_proof(
        &self,
        row: &Document,
        reservation: &mut Document,
        filter: &mut Document,
    ) -> Result<bool, ApplyError> {
        let marker = self.checkout_marker()?;
        let stored = StoredEvidence {
            reservation: match row.get(PURGE_RESERVATION) {
                None => StoredReservation::Absent,
                Some(Bson::Document(held)) => StoredReservation::Held(held),
                Some(_) => StoredReservation::Unreadable,
            },
            checkout: row.get(WORKTREE_REFUSAL),
        };
        let bound = bound_evidence(
            self.proof.ended(),
            stored,
            |held| held == &*reservation,
            |held| Some(held) == marker.as_ref(),
        );
        let marker = marker.map(|marker| (WORKTREE_REFUSAL.to_owned(), marker));
        match bound {
            None => return Ok(false),
            Some(BoundEvidence::Reservation) => {
                filter.insert(PURGE_RESERVATION, &*reservation);
            }
            Some(BoundEvidence::ReservationWithCheckout) => {
                filter.insert(PURGE_RESERVATION, &*reservation);
                reservation.extend(marker);
            }
            Some(BoundEvidence::Checkout) => filter.extend(marker),
        }
        Ok(true)
    }

    // formal: blocked — Encode the refused checkout of this proof. | BSON | A Purge has none. | agent_startup_refusal::a_receiver_is_bound_only_by_its_own_evidence
    fn checkout_marker(&self) -> Result<Option<Bson>, ApplyError> {
        match self.proof {
            StartupRollbackProof::Purged(_) => Ok(None),
            StartupRollbackProof::Worktree(refusal) => {
                serialize_to_bson(refusal).map(Some).map_err(invalid)
            }
        }
    }

    // formal: blocked — Encode the evidence of the Purge. | BSON | A refused checkout stores Null. | agent_startup_refusal::a_failed_startup_shows_what_ended_it
    pub fn purge_proof(&self) -> Result<Bson, ApplyError> {
        match self.proof {
            StartupRollbackProof::Purged(proof) => {
                serialize_to_bson(proof.observation()).map_err(invalid)
            }
            StartupRollbackProof::Worktree(_) => Ok(Bson::Null),
        }
    }

    // formal: core — Give the Agent and its Worktree the end that the proof shows, and name the failure. | Layer 2 Agent and Worktree | A Purge fails the first message and removes the Worktree. A refused checkout keeps the message and records the cleanup of its Worktree. | agent_log_segments::startup_failure::worktree_refusal::rules::refused_open_fits
    pub fn project_reason(
        &self,
        agent: &mut Agent,
        worktree: &mut Worktree,
        reservation: &Document,
    ) -> Result<TypedFailure, ApplyError> {
        let refusal = match self.proof {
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
                return startup_failure(self.cause, reservation);
            }
            StartupRollbackProof::Worktree(refusal) => refusal,
        };
        let marker = serialize_to_bson(refusal).map_err(invalid)?;
        let open = RefusedOpen {
            checkout: reservation.get(WORKTREE_REFUSAL),
            request: reservation.get_str("open_payload_sha256").ok(),
            skill_refused: reservation.contains_key(SKILL_FAILURE),
            debts: agent.work.cleanup_debt.len(),
            receipts: agent.work.receipts.len(),
            ready_at: agent.ready_at.as_deref(),
            conversation: agent.conversation.conversation_id.as_deref(),
            generation: agent.conversation.runtime_generation,
        };
        if !refused_open_fits(&open, &refusal.request_sha256, |held| held == &marker) {
            return Err(invalid(
                "Agent checkout refusal disagrees with its original Open",
            ));
        }
        let workspace = &self.rollback.claim.workspace;
        let debt = worktree_add_cleanup_debt(workspace, worktree);
        agent.work.cleanup_debt.push(debt);
        worktree
            .transition(WorktreeStatus::Failed)
            .map_err(invalid)?;
        Ok(refusal.failure())
    }

    // formal: core — Keep the first command queued only after a checkout that a person can repair. | Layer 2 Agent origin | Each origin is passed on by its kind. | agent_log_segments::startup_failure::worktree_refusal::rules::command_waits
    pub fn retains_command(&self) -> bool {
        let origin = match &self.rollback.claim.agent.origin {
            AgentOrigin::Manual => StartOrigin::Manual,
            AgentOrigin::WorkspaceProfile { .. } => StartOrigin::WorkspaceProfile,
            AgentOrigin::Lifecycle { .. } => StartOrigin::Lifecycle,
            AgentOrigin::Trigger { .. } => StartOrigin::Trigger,
        };
        command_waits(self.proof.ended(), origin)
    }

    // formal: core — Refuse a startup whose stored first command changed since its claim. | MongoDB driver | The application reads the command on the caller's transaction. | agent_log_segments::startup_failure::worktree_refusal::rules::command_unchanged
    pub async fn check_startup_command<S>(
        &self,
        store: &S,
        read_command: ReadCommand<S>,
        scope: &mut TransactionScope<'_>,
        row: &Document,
        agent: &Agent,
    ) -> Result<(), ApplyError> {
        let claim = self.rollback.claim;
        let durable = read_command(store, row, agent, scope.session()).await?;
        let stored = FirstCommand {
            receipt: durable.receipt.as_ref(),
            hold: durable.hold.as_deref(),
        };
        let claimed = FirstCommand {
            receipt: claim.first_command.as_ref(),
            hold: claim.first_command_hold.as_deref(),
        };
        let waits = self.retains_command();
        if !command_unchanged(stored, durable.pending, claimed, waits, |held, own| {
            held == own
        }) {
            return Err(SandboxStoreError::Conflict.into());
        }
        Ok(())
    }

    // formal: core — Fail the claimed first command with its startup, unless it stays queued. | MongoDB driver | The application fails the command on the caller's transaction. | agent_log_segments::startup_failure::worktree_refusal::rules::command_end
    pub async fn settle_command<S>(
        &self,
        store: &S,
        fail_command: FailCommand<S>,
        scope: &mut TransactionScope<'_>,
        fence: u64,
        failure: &CommandFailure,
    ) -> Result<(), ApplyError> {
        let claim = self.rollback.claim;
        let hold = claim.first_command_hold.as_deref();
        let claimed = FirstCommand {
            receipt: claim.first_command.as_ref(),
            hold,
        };
        match command_end(claimed, self.retains_command()) {
            CommandEnd::Nothing => Ok(()),
            CommandEnd::HoldWithoutCommand => Err(SandboxStoreError::InvalidTransaction(
                "Startup hold has no original command",
            )
            .into()),
            CommandEnd::Fail(command) => {
                fail_command(store, scope.session(), fence, command, hold, failure)
                    .await
                    .map_err(ApplyError::command)
            }
        }
    }
}
