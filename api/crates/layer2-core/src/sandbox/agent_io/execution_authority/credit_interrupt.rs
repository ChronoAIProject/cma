//! One execution fence for an already committed credit Interrupt.

use cma_access::credit_interrupt::{
    credit_interrupt_execution_matches, credit_interrupt_queue_open, InterruptCommand,
    InterruptPolicy, InterruptReservation,
};
use cma_sandbox_domain::owner_pause::{
    CreditInterruptCoordinates, CreditInterruptSnapshot, CreditPauseCoordinates, CreditPauseSnapshot,
};

use crate::Authorization;

use super::super::{AdmittedAgentCommand, AgentCommand};
use super::*;

pub(super) struct CreditExecution {
    pub(super) reservation: CreditInterruptReservation,
    pub(super) snapshot: ResourceAccessSnapshot,
    command: Box<AdmittedAgentCommand>,
}

impl ResourceAccessService {
    // formal: core — Resolve the exact private reservation through the configured store and check the original target before issuing an Interrupt-only fence. | owner_pause::credit_interrupt_target_matches
    pub async fn authorize_credit_interrupt(
        &self,
        command: &AdmittedAgentCommand,
    ) -> Result<Option<CommandExecutionAuthorization>, ResourceAccessError> {
        let envelope = &command.receipt.envelope;
        if envelope.command != AgentCommand::Interrupt {
            return Ok(None);
        }
        command
            .validate()
            .map_err(|_| ResourceAccessStoreError::Corrupt)?;
        let deadline = tokio::time::Instant::now() + MAX_MEMBERSHIP_AGE;
        let Some(reservation) = self.read_credit_interrupt_reservation(command).await? else {
            return Ok(None);
        };
        let actor = envelope
            .actor
            .ordinary_subject()
            .ok_or(AccessError::NotFound)?;
        let caller = Caller::new(actor.clone(), Authorization::none());
        let snapshot = self
            .read_credit_interrupt_snapshot(&reservation.payer, &target(envelope))
            .await?;
        let credit = CreditExecution {
            reservation,
            snapshot,
            command: Box::new(command.clone()),
        };
        credit.require_target(&credit.snapshot)?;
        let fence = Arc::new(CommandExecutionFence {
            authority: ExecutionAuthority::CreditInterrupt(credit),
            envelope: envelope.clone(),
            pending_interrupt: None,
            capability: ResourceCapability::OperateAgent,
            deadline,
        });
        fence.require_current()?;
        Ok(Some(CommandExecutionAuthorization {
            caller,
            access: self.clone(),
            fence,
            source_guard: None,
        }))
    }
}

impl CreditExecution {
    // formal: core — Read the wall clock and parse the exact original queue deadline. | credit_interrupt::credit_interrupt_queue_open
    pub(super) fn require_queue_window(&self) -> Result<(), ResourceAccessError> {
        if !credit_interrupt_queue_open(
            crate::seconds_from_rfc3339(&crate::now_rfc3339()),
            crate::seconds_from_rfc3339(&self.command.queue_deadline),
        ) {
            return Err(AccessError::RevalidationRequired.into());
        }
        Ok(())
    }

    // formal: core — Keep the exact committed reservation and qualify the same current target before the final writer. | owner_pause::credit_interrupt_target_matches
    pub(super) async fn current_snapshot(
        &self,
        access: &ResourceAccessService,
    ) -> Result<ResourceAccessSnapshot, ResourceAccessError> {
        let reservation = access
            .read_credit_interrupt_reservation(&self.command)
            .await?;
        if reservation.as_ref() != Some(&self.reservation) {
            return Err(ResourceAccessStoreError::Conflict.into());
        }
        access
            .read_credit_interrupt_snapshot(
                &self.reservation.payer,
                &target(&self.command.receipt.envelope),
            )
            .await
    }

    // formal: core — Check the actual personal scope, policy fence and both original runtime generations and turn using the original records. | cma_access::credit_interrupt::credit_interrupt_execution_matches
    pub(super) fn require_target(
        &self,
        snapshot: &ResourceAccessSnapshot,
    ) -> Result<(), ResourceAccessError> {
        let reservation = &self.reservation;
        let envelope = &self.command.receipt.envelope;
        let lineage = &snapshot.lineage;
        let sandbox = &lineage.sandbox;
        let agent = lineage.agent.as_ref().ok_or(AccessError::NotFound)?;
        let scope = snapshot.scope(&target(envelope))?;
        if !credit_interrupt_execution_matches(
            InterruptCommand {
                id: envelope.command_id.as_str(),
                agent: envelope.agent_id.as_str(),
                turn: self.command.target_turn,
                owner: &envelope.owner,
            },
            InterruptReservation {
                command: reservation.command.as_str(),
                agent: reservation.agent.as_str(),
                turn: reservation.response.turn_sequence,
                payer: &reservation.payer,
                policy_revision: reservation.policy.policy_revision,
            },
            InterruptPolicy {
                owner: &scope.owner,
                revision: snapshot.fence().policy_revision,
            },
            (
                CreditPauseCoordinates {
                    payer: reservation.payer.as_str(),
                    sandbox: reservation.policy.sandbox_id.as_str(),
                    created_at: &reservation.policy.sandbox_created_at,
                    generation: reservation.sandbox_runtime_generation,
                },
                CreditPauseSnapshot {
                    payer: sandbox.owner.as_str(),
                    sandbox: sandbox.id.as_str(),
                    created_at: &sandbox.created_at,
                    status: sandbox.status,
                    retired_at: sandbox.retired_at.as_deref(),
                    generation: sandbox
                        .runtime
                        .as_ref()
                        .and_then(|runtime| runtime.provision_generation),
                    generation_high_water: sandbox.lifecycle.runtime_generation_high_water,
                },
            ),
            (
                CreditInterruptCoordinates {
                    payer: reservation.payer.as_str(),
                    sandbox: reservation.policy.sandbox_id.as_str(),
                    agent: reservation.agent.as_str(),
                    created_at: &reservation.agent_created_at,
                    generation: reservation.agent_runtime_generation,
                    turn: reservation.response.turn_sequence,
                },
                CreditInterruptSnapshot {
                    payer: agent.owner.as_str(),
                    sandbox: agent.sandbox_id.as_str(),
                    agent: agent.id.as_str(),
                    created_at: &agent.created_at,
                    generation: agent.conversation.runtime_generation,
                    active_turn: agent.conversation.active_turn,
                },
            ),
        ) {
            return Err(ResourceAccessStoreError::Conflict.into());
        }
        Ok(())
    }
}
