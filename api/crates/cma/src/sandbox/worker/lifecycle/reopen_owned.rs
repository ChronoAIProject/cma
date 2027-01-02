//! Immutable retained Agent coordinates carried from admission through batch publication.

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
use cma_operation_runner::fenced_timeout::revive_rules::{
    retained_reopen_position_matches, ReviveParticipant,
};

use super::reopen_rules::{self, native_reopen_choices};
use super::tombstones::bind_tombstones;

/// The action distinguishes the target image from the anchored rollback image.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReopenAttempt {
    Revive,
    UpdateTarget,
    UpdateRollback { deadline_at_ms: i64 },
}

impl ReopenAttempt {
    fn operation(self) -> MajorOpKind {
        match self {
            Self::Revive => MajorOpKind::ReviveSandbox,
            Self::UpdateTarget | Self::UpdateRollback { .. } => MajorOpKind::UpdateSandboxImage,
        }
    }

    pub(super) fn deadline(self, lease: &ActiveOpLease) -> i64 {
        match self {
            Self::Revive | Self::UpdateTarget => lease.deadline_at_ms,
            Self::UpdateRollback { deadline_at_ms } => deadline_at_ms,
        }
    }

    fn phase(self) -> OpExecPhase {
        match self {
            Self::Revive | Self::UpdateTarget => OpExecPhase::Executing,
            Self::UpdateRollback { .. } => OpExecPhase::FencingRollback,
        }
    }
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

#[derive(Debug, PartialEq, Eq, Serialize)]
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
    // formal: open — Each sorted position is qualified including repeat refusal; the initial claim, exact key and the complete batch construction need joined coverage.
    pub(crate) fn new(
        authority: ReopenAuthority<'_>,
        credential: CredentialPlan,
        tombstones: Vec<RetainedDirectoryTombstone>,
        mut slots: Vec<(&Agent, ReopenAgent)>,
    ) -> Result<Self> {
        let ReopenAuthority {
            lease,
            originating_fence,
            owner_epoch,
            runtime,
            attempt,
            now_ms,
        } = authority;
        if lease.op_kind != attempt.operation()
            || lease.phase != attempt.phase()
            || now_ms >= lease.lease_until_ms
            || now_ms >= attempt.deadline(lease)
            || owner_epoch == 0
            || runtime.sandbox_id.is_empty()
            || runtime.generation == 0
            || runtime.boot_id.len() != 32
            || !runtime
                .boot_id
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            || !layer3_adapter::valid_home_identity(&runtime.home_identity)
        {
            return Err(AdapterError::Rejected(
                "retained reopen requires live operation and runtime authority".into(),
            ));
        }
        let action = reopen_action(lease.op_kind, lease.phase).expect("qualified reopen operation");
        let op_key = lease
            .effect_keys(&runtime.sandbox_id)
            .supervisor_operation_key(action);
        if originating_fence == 0
            || op_key
                != DeterministicKeyTree::new(&runtime.sandbox_id, &lease.op_id, originating_fence)
                    .supervisor_operation_key(action)
        {
            return Err(AdapterError::Rejected(
                "retained reopen has a different originating fence".into(),
            ));
        }

        slots.sort_by(|(left, _), (right, _)| left.id.cmp(&right.id));
        let mut positions = Vec::with_capacity(slots.len());
        for (agent, plan) in &slots {
            let conversation_id = plan.conversation_id.0.as_ref();
            if !retained_reopen_position_matches(
                (agent.sandbox_id.as_str(), &runtime.sandbox_id),
                agent.status,
                agent_publication_position(agent),
                (plan.agent_id.as_str(), conversation_id),
                positions.last().map(|prior: &RetainedAgentPosition| prior.id.as_str()),
            ) {
                return Err(AdapterError::Rejected(
                    "retained reopen contains an invalid Agent or conversation".into(),
                ));
            }
            positions.push(RetainedAgentPosition {
                id: agent.id.clone(),
                owner: agent.owner.clone(),
                workspace_id: agent.workspace_id.clone(),
                worktree_id: agent.worktree_id.clone(),
                revision: agent.revision,
                conversation_id: conversation_id.to_owned(),
                last_seq: agent.conversation.last_seq,
                runtime_generation: agent.conversation.runtime_generation,
            });
        }

        let tombstones = bind_tombstones(tombstones, &runtime)?;
        Ok(Self {
            request: RestoreAndReopenBatchRequest::new_v4(
                lease.op_fence,
                RestoreAndReopenBatchPayload {
                    rt_op_id: op_key.as_str().to_owned(),
                    credential,
                    pending_dir_tombstones: tombstones,
                    agents: slots.into_iter().map(|(_, plan)| plan).collect(),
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

        assert!(admit()
            .dispatched_fixture(runtime.clone(), receipt.clone())
            .verify_publication(
                &current,
                &RuntimeHandle::new("different-persisted-handle"),
                std::slice::from_ref(&agent),
            )
            .is_err());
        let mut advanced = agent.clone();
        advanced.conversation.last_seq += 1;
        assert!(admit()
            .dispatched_fixture(runtime.clone(), receipt.clone())
            .verify_publication(&current, &runtime, &[advanced])
            .is_err());
        assert!(admit()
            .dispatched_fixture(runtime.clone(), receipt.clone())
            .verify_publication(&current, &runtime, &[])
            .is_err());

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
