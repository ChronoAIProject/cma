//! Immutable retained Agent coordinates carried from admission through batch publication.

use cma_operation_runner::fenced_timeout::revive_rules::{
    retained_reopen_construction, retained_reopen_origin, retained_reopen_roster,
    ReopenConstruction, ReopenConstructionStep, ReopenRosterRow, RetainedReopenClaim,
    ReviveParticipant,
};
use layer2_core::operation_keys::{DerivedOpKey, DeterministicKeyTree};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{Agent, AgentStatus, Sandbox};
use layer2_core::{AgentId, SubjectId, WorkspaceId, WorktreeId};
use layer3_adapter::wire::v4::{
    CredentialPlan, MutationProvenance, ReopenAgent, RestoreAndReopenBatchPayload,
    RestoreAndReopenBatchRequest, RetainedDirectoryTombstone, RuntimeIdentity,
};
use layer3_adapter::{AdapterError, Result};
use serde::Serialize;

use super::reopen_refusal::{attempt_view, receiver_view};
use super::reopen_rules::{self, native_reopen_choices};
use super::tombstones::bind_tombstones;

/// The action distinguishes the target image from the anchored rollback image.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReopenAttempt {
    Revive,
    UpdateTarget,
    UpdateRollback { deadline_at_ms: i64 },
}

// formal: core — Select the action for a locally planned leg with no external fence to compare. | sandbox::worker::lifecycle::reopen_rules::reopen_action
fn reopen_action(kind: MajorOpKind, phase: OpExecPhase) -> Option<&'static str> {
    reopen_rules::reopen_action(kind, phase, None)
}

// formal: core — Derive the supervisor key from the selected leg and the Sandbox lease's persisted operation identity. | sandbox::worker::lifecycle::reopen_rules::reopen_action
fn expected_reopen_key(sandbox: &Sandbox, fence: u64) -> Option<(u64, DerivedOpKey)> {
    let lease = sandbox.operation_lease()?;
    let action =
        reopen_rules::reopen_action(lease.op_kind, lease.phase, Some((lease.op_fence, fence)))?;
    let key = lease
        .effect_keys(sandbox.id.as_str())
        .supervisor_operation_key(action);
    Some((lease.op_fence, key))
}

// formal: core — Match the lease fence and derived supervisor key to the runtime observation. | sandbox::worker::lifecycle::reopen_rules::native_reopen_choices
pub(crate) fn belongs_to_sandbox_reopen(
    sandbox: &Sandbox,
    runtime_operation: &str,
    fence: u64,
) -> bool {
    restore_choices_for_sandbox_reopen(sandbox, runtime_operation, fence, None, None)
}

// formal: core — Forward the exact expected key and receipt fields from the observed attachment. | sandbox::worker::lifecycle::reopen_rules::native_reopen_choices
pub(crate) fn restore_choices_for_sandbox_reopen(
    sandbox: &Sandbox,
    runtime_operation: &str,
    fence: u64,
    application_revision: Option<u64>,
    active_turn: Option<u64>,
) -> bool {
    let expected = expected_reopen_key(sandbox, fence);
    let observation = expected.as_ref().map(|(fence, key)| (*fence, key.as_str()));
    native_reopen_choices(
        observation,
        runtime_operation,
        fence,
        application_revision,
        active_turn,
    )
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct RetainedAgentPosition {
    pub(crate) id: AgentId,
    pub(crate) owner: SubjectId,
    pub(crate) workspace_id: WorkspaceId,
    pub(crate) worktree_id: WorktreeId,
    pub(crate) revision: u64,
    pub(crate) conversation_id: String,
    pub(crate) last_seq: u64,
    pub(crate) runtime_generation: Option<u64>,
}

impl RetainedAgentPosition {
    // formal: no decision — Borrow the exact position recorded with the original reopen batch.
    pub(super) fn publication_position(&self) -> ReviveParticipant<'_> {
        ReviveParticipant {
            id: self.id.as_str(),
            owner: self.owner.as_str(),
            workspace: self.workspace_id.as_str(),
            worktree: self.worktree_id.as_str(),
            revision: self.revision,
            conversation: Some(self.conversation_id.as_str()),
            sequence: self.last_seq,
            generation: self.runtime_generation,
        }
    }
}

// formal: no decision — Borrow the persisted Agent position before publication.
pub(super) fn agent_publication_position(agent: &Agent) -> ReviveParticipant<'_> {
    ReviveParticipant {
        id: agent.id.as_str(),
        owner: agent.owner.as_str(),
        workspace: agent.workspace_id.as_str(),
        worktree: agent.worktree_id.as_str(),
        revision: agent.revision,
        conversation: agent.conversation.conversation_id.as_deref(),
        sequence: agent.conversation.last_seq,
        generation: agent.conversation.runtime_generation,
    }
}

pub(crate) struct ReopenAuthority<'a> {
    pub(crate) lease: &'a ActiveOpLease,
    pub(crate) originating_fence: u64,
    pub(crate) owner_epoch: u64,
    pub(crate) runtime: RuntimeIdentity,
    pub(crate) attempt: ReopenAttempt,
    pub(crate) now_ms: i64,
}

pub(crate) struct RetainedReopenBatch {
    pub(super) request: RestoreAndReopenBatchRequest,
    pub(super) positions: Vec<RetainedAgentPosition>,
    pub(super) lease: ActiveOpLease,
    pub(super) owner_epoch: u64,
    pub(super) attempt: ReopenAttempt,
}

impl RetainedReopenBatch {
    // formal: open — cma_operation_runner::fenced_timeout::revive_rules::retained_reopen_construction and retained_reopen_roster select the live key and roster. The shared cma_sandbox_ops::worker::lifecycle::tombstones::bind_tombstones still needs the owning sort and dedup proof.
    pub(crate) fn new(
        authority: ReopenAuthority<'_>,
        credential: CredentialPlan,
        tombstones: Vec<RetainedDirectoryTombstone>,
        slots: Vec<(&Agent, ReopenAgent)>,
    ) -> Result<Self> {
        let ReopenAuthority {
            lease,
            originating_fence,
            owner_epoch,
            runtime,
            attempt,
            now_ms,
        } = authority;
        let claim = RetainedReopenClaim {
            lease,
            owner_epoch,
            attempt: attempt_view(attempt),
        };
        if !matches!(
            retained_reopen_construction::<(), AdapterError>(ReopenConstruction::Claim(
                claim,
                receiver_view(&runtime),
                now_ms,
            )),
            ReopenConstructionStep::DeriveKey,
        ) {
            return Err(AdapterError::Rejected(
                "retained reopen requires live operation and runtime authority".into(),
            ));
        }
        let action = reopen_action(lease.op_kind, lease.phase).expect("qualified reopen operation");
        let op_key = lease
            .effect_keys(&runtime.sandbox_id)
            .supervisor_operation_key(action);
        let originating_key = retained_reopen_origin(originating_fence).map(|origin| {
            DeterministicKeyTree::new(&runtime.sandbox_id, &lease.op_id, origin)
                .supervisor_operation_key(action)
        });
        let ReopenConstructionStep::ReadRoster {
            key,
            write_fence,
            originating_fence,
        } = retained_reopen_construction::<(), AdapterError>(ReopenConstruction::Key(
            originating_fence,
            originating_key.as_ref().map(DerivedOpKey::as_str),
            op_key.as_str(),
            lease.op_fence,
        ))
        else {
            return Err(AdapterError::Rejected(
                "retained reopen has a different originating fence".into(),
            ));
        };

        let mut roster = slots
            .iter()
            .map(|(agent, plan)| {
                let position = agent_publication_position(agent);
                (
                    agent.id.as_str(),
                    ReopenRosterRow {
                        parent: agent.sandbox_id.as_str(),
                        status: agent.status,
                        position,
                        planned: (plan.agent_id.as_str(), plan.conversation_id.0.as_ref()),
                        agent: *agent,
                        plan,
                    },
                )
            })
            .collect::<Vec<_>>();
        if !retained_reopen_roster(&runtime.sandbox_id, &mut roster) {
            return Err(AdapterError::Rejected(
                "retained reopen contains an invalid Agent or conversation".into(),
            ));
        }
        let mut positions = Vec::with_capacity(roster.len());
        let mut agents = Vec::with_capacity(roster.len());
        for (_, row) in roster {
            let agent = row.agent;
            positions.push(RetainedAgentPosition {
                id: agent.id.clone(),
                owner: agent.owner.clone(),
                workspace_id: agent.workspace_id.clone(),
                worktree_id: agent.worktree_id.clone(),
                revision: agent.revision,
                conversation_id: row.planned.1.to_owned(),
                last_seq: agent.conversation.last_seq,
                runtime_generation: agent.conversation.runtime_generation,
            });
            agents.push(row.plan.clone());
        }

        let (tombstones, agents, positions) = match retained_reopen_construction(
            ReopenConstruction::Tombstones(
                bind_tombstones(tombstones, &runtime).map(|bound| (bound, agents, positions)),
            ),
        ) {
            ReopenConstructionStep::Build(material) => material,
            ReopenConstructionStep::InvalidTombstones(error) => return Err(error),
            _ => unreachable!("the constructor has validated its roster and directories"),
        };
        Ok(Self {
            request: RestoreAndReopenBatchRequest::new_v4(
                write_fence,
                RestoreAndReopenBatchPayload {
                    rt_op_id: key.to_owned(),
                    credential,
                    pending_dir_tombstones: tombstones,
                    agents,
                },
                MutationProvenance {
                    originating_fence,
                    runtime,
                    workspace_id: None,
                },
            ),
            positions,
            lease: lease.clone(),
            owner_epoch,
            attempt,
        })
    }

    pub(crate) fn request(&self) -> &RestoreAndReopenBatchRequest {
        &self.request
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer3_adapter::wire::v4::{RestoreAndReopenBatchReceipt, RestoreAndReopenBatchResponse};
    use layer3_adapter::RuntimeCredential;

    fn authority(lease: &ActiveOpLease) -> ReopenAuthority<'_> {
        ReopenAuthority {
            lease,
            originating_fence: 1,
            owner_epoch: 4,
            runtime: RuntimeIdentity {
                sandbox_id: "sbx_retained".into(),
                generation: 8,
                home_identity: "a".repeat(43),
                boot_id: "b".repeat(32),
            },
            attempt: ReopenAttempt::Revive,
            now_ms: 2,
        }
    }

    fn lease(operation: MajorOpKind) -> ActiveOpLease {
        ActiveOpLease::successor(None, "reopen".into(), operation, "member-a".into(), 1).unwrap()
    }

    fn batch(authority: ReopenAuthority<'_>) -> Result<RetainedReopenBatch> {
        let tombstone = RetainedDirectoryTombstone {
            home_identity: authority.runtime.home_identity.clone(),
            incarnation_id: "wsp_previous".into(),
            path: "/home/test/retired".into(),
        };
        RetainedReopenBatch::new(
            authority,
            CredentialPlan {
                value: RuntimeCredential::new(""),
                custody_generation: None,
                github_route: None,
            },
            vec![tombstone.clone(), tombstone],
            Vec::new(),
        )
    }

    fn response(batch: &RetainedReopenBatch) -> RestoreAndReopenBatchResponse {
        RestoreAndReopenBatchResponse::new(
            batch.request.authority_fence,
            RestoreAndReopenBatchReceipt {
                rt_op_id: batch.request.request.rt_op_id.clone(),
                agents: Vec::new(),
            },
        )
    }

    #[test]
    fn revive_rejects_a_changed_payload_receiver_before_dispatch() {
        let lease = lease(MajorOpKind::ReviveSandbox);
        let authority = authority(&lease);
        let runtime = authority.runtime.clone();
        let batch = batch(authority).unwrap();
        let mut observed: layer3_adapter::RuntimeStatus = serde_json::from_value(
            serde_json::json!({
                "sandbox_id": runtime.sandbox_id,
                "generation": runtime.generation,
                "home_identity": runtime.home_identity,
                "boot_id": runtime.boot_id,
                "installation_ready": true,
                "credential_ready": true,
                "restore_pending": false,
                "agent_processes": 0,
            }),
        )
        .unwrap();
        // This is the same check the dispatch worker runs before encoding and
        // confirming the batch.
        assert_eq!(
            super::super::home_recovery::revive_receiver_identity(&batch, &observed).unwrap(),
            runtime
        );
        observed.boot_id = "c".repeat(32);
        assert!(matches!(
            super::super::home_recovery::revive_receiver_identity(&batch, &observed),
            Err(super::super::support::RetainedEffectError::Adapter(AdapterError::Rejected(message)))
                if message == "Revive payload receiver differs from verified boot"
        ));
    }

    #[test]
    fn retained_reopen_constructor_refuses_expired_and_malformed_authority() {
        let mut claimed = lease(MajorOpKind::UpdateSandboxImage);
        claimed.phase = OpExecPhase::FencingRollback;
        claimed.deadline_at_ms = 10;
        claimed.lease_until_ms = 20;

        let rollback = |deadline_at_ms, now_ms| {
            let mut claim = authority(&claimed);
            claim.attempt = ReopenAttempt::UpdateRollback { deadline_at_ms };
            claim.now_ms = now_ms;
            claim
        };
        let accepts = batch(rollback(15, 14)).unwrap();
        assert_eq!(accepts.request().authority_fence, claimed.op_fence);
        assert_eq!(accepts.request().request.agents.len(), 0);
        assert_eq!(accepts.request().request.pending_dir_tombstones.len(), 1);

        let mut wrong_boot = rollback(15, 14);
        wrong_boot.runtime.boot_id = "B".repeat(32);
        let mut wrong_phase = rollback(15, 14);
        wrong_phase.attempt = ReopenAttempt::UpdateTarget;
        for refused in [rollback(15, 15), rollback(21, 20), wrong_boot, wrong_phase] {
            assert!(matches!(
                batch(refused),
                Err(AdapterError::Rejected(message))
                    if message == "retained reopen requires live operation and runtime authority"
            ));
        }
    }

    #[test]
    fn retained_reopen_requires_original_key_after_takeover() {
        let admitted = lease(MajorOpKind::ReviveSandbox);
        let original = batch(authority(&admitted)).unwrap();
        let successor = admitted.take_over("member-b".into(), 2).unwrap();
        let retry = batch(authority(&successor)).unwrap();
        assert_eq!(
            retry.request().request.rt_op_id,
            original.request().request.rt_op_id,
        );
        assert_eq!(retry.request().authority_fence, successor.op_fence);
        assert_ne!(successor.originating_fence(), successor.op_fence);

        for originating_fence in [0, successor.op_fence] {
            let mut changed = authority(&successor);
            changed.originating_fence = originating_fence;
            assert!(matches!(
                batch(changed),
                Err(AdapterError::Rejected(message))
                    if message == "retained reopen has a different originating fence"
            ));
        }
    }

    #[test]
    fn retained_reopen_retries_the_admitted_key_across_takeover() {
        let incumbent = lease(MajorOpKind::ReviveSandbox);
        let first = batch(authority(&incumbent)).unwrap();
        let first_receipt = response(&first);
        let successor = incumbent.take_over("member-b".into(), 2).unwrap();
        let retry = batch(authority(&successor)).unwrap();
        assert_eq!(retry.request().request, first.request().request);
        assert_eq!(retry.request().request.pending_dir_tombstones.len(), 1);
        assert_eq!(retry.request().authority_fence, successor.op_fence);
        assert_eq!(
            first.verify(&authority(&successor), &first_receipt),
            Err(AdapterError::StaleFence {
                current_fence: successor.op_fence
            }),
        );
        let current = response(&retry);
        assert!(retry
            .verify(&authority(&successor), &current)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn retained_reopen_refuses_expired_claim_replaced_boot_and_lost_owner_epoch() {
        let lease = lease(MajorOpKind::ReviveSandbox);
        let mut expired = authority(&lease);
        expired.now_ms = lease.lease_until_ms;
        assert!(batch(expired).is_err());

        let mut replacement_boot = authority(&lease);
        replacement_boot.runtime.boot_id = "c".repeat(32);
        let mut replacement_owner = authority(&lease);
        replacement_owner.owner_epoch += 1;
        let mut stale_claim = authority(&lease);
        stale_claim.now_ms = lease.lease_until_ms;

        for current in [replacement_boot, replacement_owner, stale_claim] {
            let admitted = batch(authority(&lease)).unwrap();
            let receipt = response(&admitted);
            assert!(admitted.verify(&current, &receipt).is_err());
        }
    }

    #[tokio::test]
    async fn retained_publication_uses_the_last_paused_row_for_each_agent() {
        use crate::sandbox::worker::SandboxWorker;
        use layer3_adapter::wire::v4::{AgentProcessPlan, AgentReopenOutcome, Reopened};
        use layer3_adapter::{AgentSlot, ConversationId, RuntimeHandle};

        let agent = SandboxWorker::retained_reopen_agent_fixture().await;
        let lease = lease(MajorOpKind::ReviveSandbox);
        let mut current = authority(&lease);
        current.runtime.sandbox_id = agent.sandbox_id.to_string();
        let slot = AgentSlot::new(agent.id.to_string());
        let conversation = ConversationId::new(agent.conversation.conversation_id.clone().unwrap());
        let handle = RuntimeHandle::new("fixture-runtime");
        let verify = |roster: &[Agent]| {
            let admitted = RetainedReopenBatch::new(
                ReopenAuthority {
                    runtime: current.runtime.clone(),
                    ..current
                },
                CredentialPlan {
                    value: RuntimeCredential::new(""),
                    custody_generation: None,
                    github_route: None,
                },
                Vec::new(),
                vec![(
                    &agent,
                    ReopenAgent {
                        agent_id: slot.clone(),
                        conversation_id: conversation.clone(),
                        cwd: "/home/test/work".into(),
                        home: "/home/test/agent".into(),
                        launch: AgentProcessPlan {
                            program: "fixture-agent".into(),
                            args: Vec::new(),
                            env: Default::default(),
                        },
                    },
                )],
            )
            .unwrap();
            let mut receipt = response(&admitted);
            receipt.receipt.agents.push(AgentReopenOutcome::Reopened(Reopened {
                agent_id: slot.clone(),
                conversation_id: conversation.clone(),
            }));
            admitted
                .dispatched_fixture(handle.clone(), receipt)
                .verify_publication(&current, &handle, roster)
        };

        let mut advanced = agent.clone();
        advanced.conversation.last_seq += 1;
        let mut ready = advanced.clone();
        ready.status = AgentStatus::Ready;
        let verified = verify(&[advanced.clone(), agent.clone(), ready]).unwrap();
        assert_eq!(verified.outcomes()[0].0.last_seq, agent.conversation.last_seq);
        assert!(matches!(
            verify(&[agent.clone(), advanced]),
            Err(AdapterError::Rejected(message))
                if message == "retained reopen participant authority or output position changed"
        ));
        let mut extra = agent.clone();
        extra.id = AgentId::generate();
        assert!(matches!(
            verify(&[agent.clone(), extra]),
            Err(AdapterError::Rejected(message))
                if message == "retained reopen participant authority or output position changed"
        ));
    }

    #[tokio::test]
    async fn retained_publication_keeps_fault_postimages_and_first_model_refusal() {
        use crate::sandbox::worker::SandboxWorker;
        use layer2_core::sandbox::store::SandboxStoreError;
        use layer2_core::sandbox::{AgentLogKind, TypedFailure};
        use layer3_adapter::wire::v4::{AgentFault, AgentProcessPlan, AgentReopenOutcome, Reopened};
        use layer3_adapter::{AgentSlot, ConversationId, RuntimeHandle};

        let original = SandboxWorker::retained_reopen_agent_fixture().await;
        let lease = lease(MajorOpKind::ReviveSandbox);
        let mut current = authority(&lease);
        current.runtime.sandbox_id = original.sandbox_id.to_string();
        let handle = RuntimeHandle::new("fixture-runtime");
        let at = "2026-01-01T00:00:00Z";
        let slot = AgentSlot::new(original.id.to_string());
        let conversation = ConversationId::new(
            original.conversation.conversation_id.clone().unwrap(),
        );
        let publish = |agent: &Agent, outcome: AgentReopenOutcome| {
            let admitted = RetainedReopenBatch::new(
                ReopenAuthority {
                    runtime: current.runtime.clone(),
                    ..current
                },
                CredentialPlan {
                    value: RuntimeCredential::new(""),
                    custody_generation: None,
                    github_route: None,
                },
                Vec::new(),
                vec![(
                    agent,
                    ReopenAgent {
                        agent_id: slot.clone(),
                        conversation_id: conversation.clone(),
                        cwd: "/home/test/work".into(),
                        home: "/home/test/agent".into(),
                        launch: AgentProcessPlan {
                            program: "fixture-agent".into(),
                            args: Vec::new(),
                            env: Default::default(),
                        },
                    },
                )],
            )
            .unwrap();
            let mut receipt = response(&admitted);
            receipt.receipt.agents.push(outcome);
            let roster = std::slice::from_ref(agent);
            let verified = admitted
                .dispatched_fixture(handle.clone(), receipt)
                .verify_publication(&current, &handle, roster)
                .unwrap();
            super::super::support::retained_reopen_agent_mutations(
                &verified,
                roster,
                current.runtime.generation,
                at,
            )
        };

        let fault = AgentReopenOutcome::AgentFault(AgentFault {
            agent_id: slot.clone(),
            code: "reopen-failed".into(),
            detail: "retained process refused".into(),
        });
        let changes = publish(&original, fault).unwrap();
        let [change] = changes.as_slice() else {
            panic!("expected exactly one failed Agent");
        };
        let mut expected = original.clone();
        expected.status = AgentStatus::Failed;
        expected.revision += 1;
        expected.updated_at = at.into();
        expected.conversation.last_seq += 1;
        expected.failure = Some(TypedFailure {
            class: "reopen-failed".into(),
            detail: "retained process refused".into(),
        });
        assert_eq!(change.expected_revision, original.revision);
        assert_eq!(change.agent, expected);
        assert_eq!(
            change.logs,
            [AgentLogKind::StatusChanged {
                from: AgentStatus::Paused,
                to: AgentStatus::Failed,
            }],
        );

        let opened = AgentReopenOutcome::Reopened(Reopened {
            agent_id: slot.clone(),
            conversation_id: conversation.clone(),
        });
        let mut exhausted = original.clone();
        exhausted.conversation.last_seq = u64::MAX;
        assert!(matches!(
            publish(&exhausted, opened.clone()),
            Err(SandboxStoreError::SequenceConflict)
        ));
        exhausted.revision = u64::MAX;
        let mut model = exhausted.clone();
        model.conversation.runtime_generation = Some(current.runtime.generation);
        let refusal = model.transition(AgentStatus::Ready, at.to_owned(), None).unwrap_err();
        assert!(matches!(
            publish(&exhausted, opened),
            Err(SandboxStoreError::Corrupt(message)) if message == refusal.to_string()
        ));
    }

    #[tokio::test]
    async fn retained_publication_preserves_the_original_conversation_and_output_position() {
        use crate::sandbox::worker::SandboxWorker;
        use layer3_adapter::wire::v4::{AgentProcessPlan, AgentReopenOutcome, Reopened};
        use layer3_adapter::{AgentSlot, ConversationId, RuntimeHandle};

        let agent = SandboxWorker::retained_reopen_agent_fixture().await;
        let lease = lease(MajorOpKind::ReviveSandbox);
        let mut current = authority(&lease);
        current.runtime.sandbox_id = agent.sandbox_id.to_string();
        let original = agent.conversation.conversation_id.clone().unwrap();
        let slot = AgentSlot::new(agent.id.to_string());
        let admit = || {
            RetainedReopenBatch::new(
                ReopenAuthority {
                    runtime: current.runtime.clone(),
                    ..current
                },
                CredentialPlan {
                    value: RuntimeCredential::new(""),
                    custody_generation: None,
                    github_route: None,
                },
                Vec::new(),
                vec![(
                    &agent,
                    ReopenAgent {
                        agent_id: slot.clone(),
                        conversation_id: ConversationId::new(original.clone()),
                        cwd: "/home/test/work".into(),
                        home: "/home/test/agent".into(),
                        launch: AgentProcessPlan {
                            program: "fixture-agent".into(),
                            args: Vec::new(),
                            env: Default::default(),
                        },
                    },
                )],
            )
            .unwrap()
        };
        let runtime = RuntimeHandle::new("fixture-runtime");
        let admitted = admit();
        let mut receipt = response(&admitted);
        receipt.receipt.agents = vec![AgentReopenOutcome::Reopened(Reopened {
            agent_id: slot.clone(),
            conversation_id: ConversationId::new(original.clone()),
        })];
        let verified = admitted
            .dispatched_fixture(runtime.clone(), receipt.clone())
            .verify_publication(&current, &runtime, std::slice::from_ref(&agent))
            .unwrap();
        let (position, outcome) = &verified.outcomes()[0];
        assert_eq!(position.conversation_id, original);
        assert_eq!(position.last_seq, 33);
        assert_eq!(
            position.runtime_generation,
            agent.conversation.runtime_generation
        );
        assert_eq!(outcome, &receipt.receipt.agents[0]);
        assert!(verified.acknowledged_tombstones().is_empty());
        let attachment = verified.attachment_identity(&agent.id).unwrap();
        assert_eq!(
            verified.revive_attachments(std::slice::from_ref(&agent)),
            [(agent.id.clone(), attachment.clone())],
        );
        assert!(verified.revive_attachments(&[]).is_empty());
        assert_eq!(attachment.runtime, runtime);
        assert_eq!(attachment.slot, slot);
        assert_eq!(attachment.authority_fence, receipt.authority_fence);
        assert_eq!(attachment.boot_id, current.runtime.boot_id);
        assert_eq!(attachment.rt_op_id, receipt.receipt.rt_op_id);
        assert_eq!(attachment.conversation_id.0.as_ref(), original);
        assert_eq!(attachment.stream_id, None);

        let mutations = super::super::support::retained_reopen_agent_mutations(
            &verified,
            std::slice::from_ref(&agent),
            current.runtime.generation,
            "2026-01-01T00:00:00Z",
        )
        .unwrap();
        let [change] = mutations.as_slice() else {
            panic!("expected one changed Agent");
        };
        let expected_generation = current.runtime.generation.max(
            agent.conversation.runtime_generation.unwrap() + 1,
        );
        assert_eq!(change.expected_revision, agent.revision);
        assert_eq!(change.agent.conversation.last_seq, 35);
        assert_eq!(change.agent.conversation.runtime_generation, Some(expected_generation));
        assert_eq!(change.agent.conversation.conversation_id.as_deref(), Some(original.as_str()));
        assert_eq!(
            change.logs,
            [
                layer2_core::sandbox::AgentLogKind::ConversationOpened {
                    conversation_id: original.clone(),
                    runtime_generation: expected_generation,
                },
                layer2_core::sandbox::AgentLogKind::StatusChanged {
                    from: AgentStatus::Paused,
                    to: AgentStatus::Ready,
                },
            ],
        );

        let mut wrong_receipt = receipt.clone();
        wrong_receipt.receipt.rt_op_id = "other-operation".into();
        assert!(matches!(
            admit()
                .dispatched_fixture(runtime.clone(), wrong_receipt.clone())
                .verify_publication(&current, &RuntimeHandle::new("different-persisted-handle"), &[]),
            Err(AdapterError::Rejected(message))
                if message == "retained reopen receiver handle changed before publication"
        ));
        assert!(matches!(
            admit()
                .dispatched_fixture(runtime.clone(), wrong_receipt)
                .verify_publication(&current, &runtime, &[]),
            Err(AdapterError::Rejected(message))
                if message == "runtime reopen receipt does not match the admitted batch"
        ));
        let mut advanced = agent.clone();
        advanced.conversation.last_seq += 1;
        assert!(admit()
            .dispatched_fixture(runtime.clone(), receipt.clone())
            .verify_publication(&current, &runtime, &[advanced])
            .is_err());
        assert!(matches!(
            admit()
                .dispatched_fixture(runtime.clone(), receipt.clone())
                .verify_publication(&current, &runtime, &[]),
            Err(AdapterError::Rejected(message))
                if message == "retained reopen participant authority or output position changed"
        ));

        receipt.receipt.agents[0] = AgentReopenOutcome::Reopened(Reopened {
            agent_id: slot.clone(),
            conversation_id: ConversationId::new("replacement-conversation"),
        });
        assert!(admit()
            .dispatched_fixture(runtime.clone(), receipt.clone())
            .verify_publication(&current, &runtime, std::slice::from_ref(&agent))
            .is_err());
    }

    #[test]
    fn retained_reopen_uses_an_independent_rollback_leg_deadline() {
        let target = lease(MajorOpKind::UpdateSandboxImage);
        let mut target_scope = authority(&target);
        target_scope.attempt = ReopenAttempt::UpdateTarget;
        let first = batch(target_scope).unwrap();
        let mut rollback = target
            .renew(target.lease_until_ms - 1)
            .expect("renew executing operation");
        rollback.phase = OpExecPhase::FencingRollback;
        // A recovery claim can remain live after the target expires.
        rollback.lease_until_ms = target.deadline_at_ms + 5_000;
        let mut rollback_scope = authority(&rollback);
        rollback_scope.now_ms = target.deadline_at_ms + 1;
        rollback_scope.attempt = ReopenAttempt::UpdateRollback {
            deadline_at_ms: target.deadline_at_ms + 60_000,
        };
        let attempt = batch(rollback_scope).unwrap();
        assert_ne!(
            first.request().request.rt_op_id,
            attempt.request().request.rt_op_id
        );
    }
}
