//! One execution fence for an already committed credit Interrupt.

use cma_access::credit_interrupt::{
    credit_interrupt_execution_matches, credit_interrupt_queue_open, InterruptCommand,
    InterruptPolicy, InterruptReservation,
};
use cma_sandbox_domain::owner_pause::{
    CreditInterruptCoordinates, CreditInterruptSnapshot, CreditPauseCoordinates,
    CreditPauseSnapshot,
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

    // formal: blocked — Check the committed Interrupt against the loaded resource snapshot. | ResourceAccessSnapshot and external Access rule | Pass the actual personal scope, policy revision, generations and turn to credit_interrupt_execution_matches. | sandbox::agent_io::execution_authority::credit_interrupt::tests::credit_execution_requires_the_original_snapshot_coordinates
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::AgentResponseId;
    use crate::resource_access::{ResourceLineage, ResourcePolicyRecord};
    use crate::sandbox::agent_io::{
        command_key_digest, AdmissionReceipt, AgentAuthorizationRevision, AgentCommandPolicy,
        AgentCommandSource, AgentResponseStatus, AGENT_IO_SCHEMA_VERSION,
    };
    use crate::sandbox::{tests as fixtures, AgentStatus, RuntimeBinding};

    #[test]
    fn credit_execution_requires_the_original_snapshot_coordinates() {
        let mut sandbox = fixtures::sandbox();
        sandbox.runtime = Some(RuntimeBinding {
            boot_id: None,
            runtime_id: "sandbox-runtime".into(),
            runtime_version: "test-version".into(),
            provision_generation: Some(3),
            bound_at: sandbox.created_at.clone(),
        });
        sandbox.lifecycle.runtime_generation_high_water = 3;
        let mut agent = fixtures::agent();
        agent.status = AgentStatus::Working;
        agent.conversation.conversation_id = Some("conversation".into());
        agent.conversation.runtime_generation = Some(5);
        agent.conversation.active_turn = Some(7);
        agent.conversation.last_seq = 8;

        let owner = AgentOwner::Person {
            subject: agent.owner.clone(),
        };
        let command = AgentCommand::Interrupt;
        let command_id = AgentCommandId::generate();
        let response_id = AgentResponseId::generate();
        let snapshot = ResourceAccessSnapshot {
            policy: Some(ResourcePolicyRecord {
                sandbox_id: sandbox.id.clone(),
                sandbox_created_at: sandbox.created_at.clone(),
                owner: owner.clone(),
                organization_evidence: None,
                revision: 11,
            }),
            lineage: ResourceLineage {
                sandbox,
                workspace: Some(fixtures::workspace()),
                worktree: Some(fixtures::worktree()),
                agent: Some(agent.clone()),
            },
            shares: vec![],
        };
        let mut credit = CreditExecution {
            reservation: CreditInterruptReservation {
                payer: agent.owner.clone(),
                service: "test-service".into(),
                restricted_since_revision: 1,
                command: command_id.clone(),
                policy: snapshot.fence(),
                agent: agent.id.clone(),
                agent_created_at: agent.created_at.clone(),
                agent_runtime_generation: 5,
                sandbox_runtime_generation: 3,
                response: TargetedResponse {
                    response_id: response_id.clone(),
                    turn_sequence: 7,
                },
            },
            snapshot,
            command: Box::new(AdmittedAgentCommand {
                queued_input: None,
                receipt: AdmissionReceipt {
                    envelope: AgentCommandEnvelope {
                        schema_version: AGENT_IO_SCHEMA_VERSION,
                        command_id,
                        agent_id: agent.id,
                        owner,
                        actor: AgentActor::Human {
                            subject: agent.owner,
                        },
                        source: AgentCommandSource {
                            kind: AgentSourceKind::UserInterface,
                            reference: "credit-test".into(),
                        },
                        correlation_id: "credit-test".into(),
                        authorization: AgentAuthorizationRevision {
                            authority_id: "credit-test".into(),
                            policy_revision: 11,
                            grant_revision: None,
                            replay_principal: None,
                        },
                        request_fingerprint: command.fingerprint().unwrap(),
                        command,
                        continuation: None,
                    },
                    response_id: Some(response_id),
                    admitted_at: agent.created_at,
                    agent_order: 1,
                    event_cursor: 8,
                },
                key_sha256: command_key_digest("credit-test").unwrap(),
                queue_deadline: "2099-01-01T00:00:00Z".into(),
                status: AgentResponseStatus::Queued,
                revision: 1,
                target_turn: Some(7),
                work: Default::default(),
            }),
        };
        credit.command.validate().unwrap();
        assert_eq!(credit.require_target(&credit.snapshot), Ok(()));
        let conflict = Err(ResourceAccessError::Store(
            ResourceAccessStoreError::Conflict,
        ));

        let mut changed_policy = credit.snapshot.clone();
        changed_policy.policy.as_mut().unwrap().revision = 12;
        assert_eq!(credit.require_target(&changed_policy), conflict);

        let mut restarted_sandbox = credit.snapshot.clone();
        let sandbox = &mut restarted_sandbox.lineage.sandbox;
        sandbox.runtime.as_mut().unwrap().provision_generation = Some(4);
        sandbox.lifecycle.runtime_generation_high_water = 4;
        assert_eq!(credit.require_target(&restarted_sandbox), conflict);

        let mut restarted_agent = credit.snapshot.clone();
        let conversation = &mut restarted_agent.lineage.agent.as_mut().unwrap().conversation;
        conversation.runtime_generation = Some(6);
        assert_eq!(credit.require_target(&restarted_agent), conflict);

        let mut advanced_turn = credit.snapshot.clone();
        let conversation = &mut advanced_turn.lineage.agent.as_mut().unwrap().conversation;
        conversation.active_turn = Some(8);
        assert_eq!(credit.require_target(&advanced_turn), conflict);

        credit.reservation.command = AgentCommandId::generate();
        assert_eq!(credit.require_target(&credit.snapshot), conflict);
    }
}
