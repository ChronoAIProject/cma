//! One execution fence for an already committed credit Interrupt.

use cma_access::credit_interrupt::{
    credit_interrupt_execution_matches, credit_interrupt_queue_open, InterruptCommand,
    InterruptPolicy, InterruptReservation,
};
use cma_sandbox_domain::owner_pause::{
    CreditInterruptCoordinates, CreditInterruptSnapshot, CreditPauseCoordinates,
    CreditPauseSnapshot,
};

use cma_operation_runner::fenced_timeout::turn_authority_rules::credit_turn_window;
use crate::Authorization;

use super::super::{AdmittedAgentCommand, AgentCommand};
use super::*;

pub(super) struct CreditExecution {
    pub(super) reservation: CreditInterruptReservation,
    pub(super) snapshot: ResourceAccessSnapshot,
    command: Box<AdmittedAgentCommand>,
}

impl ResourceAccessService {
    // formal: blocked — Acquire the private committed reservation and qualify the original target before issuing an Interrupt-only fence. | Resource store, clock and external Access rule | Read the actual reservation and snapshot, then call require_target and require_current before granting a fence. | sandbox::agent_io::execution_authority::credit_interrupt::tests::credit_authority_refresh_reads_the_original_reservation_and_target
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
    // formal: no decision — Supply the exact two parsed times and cma_access::credit_interrupt::credit_interrupt_queue_open to cma_operation_runner::fenced_timeout::turn_authority_rules::credit_turn_window.
    pub(super) fn require_queue_window(&self) -> Result<(), ResourceAccessError> {
        let now = crate::seconds_from_rfc3339(&crate::now_rfc3339());
        let deadline = crate::seconds_from_rfc3339(&self.command.queue_deadline);
        credit_turn_window(
            now,
            deadline,
            credit_interrupt_queue_open(now, deadline),
            AccessError::RevalidationRequired.into(),
        )
    }

    // formal: blocked — Re-read the committed reservation before refreshing the original target. | Async resource store | Require the complete reservation to match before requesting a snapshot for its payer and command target. | sandbox::agent_io::execution_authority::credit_interrupt::tests::credit_authority_refresh_reads_the_original_reservation_and_target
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
    use crate::resource_access::{
        ResourceAccessStore, ResourceLineage, ResourcePolicyRecord, ResourceShare,
        ResourceShareStore, ShareMutation, ShareMutationReceipt,
    };
    use crate::sandbox::agent_io::{
        command_key_digest, AdmissionReceipt, AgentAuthorizationRevision, AgentCommandPolicy,
        AgentCommandSource, AgentResponseStatus, AGENT_IO_SCHEMA_VERSION,
    };
    use crate::sandbox::{tests as fixtures, AgentStatus, RuntimeBinding};

    fn fixture() -> CreditExecution {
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
        CreditExecution {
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
        }
    }

    #[test]
    fn credit_execution_requires_the_original_snapshot_coordinates() {
        let mut credit = fixture();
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

    #[test]
    fn credit_queue_window_refuses_expired_or_invalid_deadlines() {
        let mut credit = fixture();
        assert_eq!(credit.require_queue_window(), Ok(()));
        for deadline in ["2001-01-01T00:00:00Z", "invalid"] {
            credit.command.queue_deadline = deadline.into();
            assert_eq!(
                credit.require_queue_window(),
                Err(AccessError::RevalidationRequired.into())
            );
        }
    }

    #[tokio::test(start_paused = true)]
    async fn fence_revalidates_the_issued_policy_and_credit_target_before_use() {
        let credit = fixture();
        let snapshot = credit.snapshot.clone();
        let fence = CommandExecutionFence {
            envelope: credit.command.receipt.envelope.clone(),
            authority: ExecutionAuthority::CreditInterrupt(credit),
            pending_interrupt: None,
            capability: ResourceCapability::OperateAgent,
            deadline: tokio::time::Instant::now() + std::time::Duration::from_secs(1),
        };
        assert_eq!(fence.require_current(), Ok(()));
        assert_eq!(fence.validate_snapshot(&snapshot), Ok(()));
        let conflict = Err(ResourceAccessStoreError::Conflict.into());
        let mut changed = snapshot.clone();
        changed.policy.as_mut().unwrap().revision += 1;
        assert_eq!(fence.validate_snapshot(&changed), conflict);
        changed = snapshot.clone();
        changed.lineage.agent.as_mut().unwrap().conversation.active_turn = Some(8);
        assert_eq!(fence.validate_snapshot(&changed), conflict);
        tokio::time::advance(std::time::Duration::from_secs(1)).await;
        let expired = Err(AccessError::RevalidationRequired.into());
        assert_eq!(fence.require_current(), expired);
        assert_eq!(fence.validate_snapshot(&changed), expired);
    }

    struct CreditStore {
        command: AdmittedAgentCommand,
        reservation: std::sync::Mutex<Option<CreditInterruptReservation>>,
        snapshot: ResourceAccessSnapshot,
        reads: std::sync::atomic::AtomicUsize,
    }

    #[async_trait::async_trait]
    impl ResourceAccessStore for CreditStore {
        async fn organization_sandboxes(
            &self,
            _: &SubjectId,
            _: &crate::sandbox::OwnerSandboxQuery,
        ) -> Result<Vec<ResourceAccessSnapshot>, ResourceAccessStoreError> {
            panic!("credit execution must not read organization inventory")
        }

        async fn shared_sandboxes(
            &self,
            _: &SubjectId,
            _: &[SubjectId],
            _: &crate::sandbox::OwnerSandboxQuery,
        ) -> Result<Vec<ResourceAccessSnapshot>, ResourceAccessStoreError> {
            panic!("credit execution must not read sharing inventory")
        }

        async fn organization_agents(
            &self,
            _: &SubjectId,
            _: &crate::sandbox::AgentListQuery,
            _: &crate::sandbox::store::PageRequest,
        ) -> Result<Vec<ResourceAccessSnapshot>, ResourceAccessStoreError> {
            panic!("credit execution must not read organization inventory")
        }

        async fn resource_access_snapshot(
            &self,
            requested: &ResourceTarget,
        ) -> Result<ResourceAccessSnapshot, ResourceAccessStoreError> {
            assert_eq!(requested, &target(&self.command.receipt.envelope));
            self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(self.snapshot.clone())
        }
    }

    #[async_trait::async_trait]
    impl ResourceShareStore for CreditStore {
        async fn credit_interrupt_reservation(
            &self,
            command: &AdmittedAgentCommand,
        ) -> Result<Option<CreditInterruptReservation>, ResourceAccessStoreError> {
            assert_eq!(command, &self.command);
            Ok(self.reservation.lock().unwrap().take())
        }

        async fn share_mutation_receipt(
            &self,
            _: &str,
        ) -> Result<Option<ShareMutationReceipt>, ResourceAccessStoreError> {
            panic!("credit execution must not read a sharing receipt")
        }

        async fn mutate_share(
            &self,
            _: ShareMutation,
        ) -> Result<ShareMutationReceipt, ResourceAccessStoreError> {
            panic!("credit execution must not write a share")
        }

        async fn resource_share(
            &self,
            _: &str,
        ) -> Result<Option<ResourceShare>, ResourceAccessStoreError> {
            panic!("credit execution must not read a share")
        }
    }

    fn copy_reservation(reservation: &CreditInterruptReservation) -> CreditInterruptReservation {
        CreditInterruptReservation {
            payer: reservation.payer.clone(),
            service: reservation.service.clone(),
            restricted_since_revision: reservation.restricted_since_revision,
            command: reservation.command.clone(),
            policy: reservation.policy.clone(),
            agent: reservation.agent.clone(),
            agent_created_at: reservation.agent_created_at.clone(),
            agent_runtime_generation: reservation.agent_runtime_generation,
            sandbox_runtime_generation: reservation.sandbox_runtime_generation,
            response: reservation.response.clone(),
        }
    }

    #[tokio::test]
    async fn credit_authority_refresh_reads_the_original_reservation_and_target() {
        use std::sync::atomic::Ordering;
        let credit = fixture();
        let store = Arc::new(CreditStore {
            command: (*credit.command).clone(),
            reservation: std::sync::Mutex::new(None),
            snapshot: credit.snapshot.clone(),
            reads: std::sync::atomic::AtomicUsize::new(0),
        });
        let access = ResourceAccessService::new(
            store.clone(),
            Arc::new(crate::sandbox::command_test_support::Authority::new()),
        );
        assert!(access
            .authorize_credit_interrupt(&credit.command)
            .await
            .unwrap()
            .is_none());
        assert_eq!(store.reads.load(Ordering::SeqCst), 0);

        *store.reservation.lock().unwrap() = Some(copy_reservation(&credit.reservation));
        let authorized = access
            .authorize_credit_interrupt(&credit.command)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(store.reads.load(Ordering::SeqCst), 1);
        *store.reservation.lock().unwrap() = Some(copy_reservation(&credit.reservation));
        assert_eq!(
            authorized.current_snapshot().await.unwrap(),
            credit.snapshot
        );
        assert_eq!(store.reads.load(Ordering::SeqCst), 2);

        let mut changed = copy_reservation(&credit.reservation);
        changed.restricted_since_revision += 1;
        *store.reservation.lock().unwrap() = Some(changed);
        assert_eq!(
            authorized.current_snapshot().await,
            Err(ResourceAccessStoreError::Conflict.into())
        );
        assert_eq!(store.reads.load(Ordering::SeqCst), 2);
    }
}
