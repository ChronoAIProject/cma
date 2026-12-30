//! Immutable retained Agent coordinates carried from admission through batch publication.

use layer2_core::operation_keys::DeterministicKeyTree;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{Agent, AgentStatus, Sandbox};
use layer2_core::{AgentId, SubjectId, WorkspaceId, WorktreeId};
use layer3_adapter::wire::v4::{
    CredentialPlan, MutationProvenance, ReopenAgent, RestoreAndReopenBatchPayload,
    RestoreAndReopenBatchRequest, RetainedDirectoryTombstone, RuntimeIdentity,
};
use layer3_adapter::{AdapterError, Result};
use serde::Serialize;

use super::reopen_rules::{
    admits_reopen, admits_reopen_slot, reopen_action, reopen_attempt_policy, reopen_origin_matches,
    reopen_position_matches, ReopenAdmission, ReopenOperation, ReopenPosition, ReopenSlot,
};
use super::tombstones::bind_tombstones;

pub use super::reopen_rules::ReopenAttempt;

// formal: blocked — Project the admitted lease's operation kind. | layer2_core re-exports native-compiled MajorOpKind | The proved reopen action and attempt policy consume this projection. | retained_reopen_uses_an_independent_rollback_leg_deadline
fn operation(kind: MajorOpKind) -> ReopenOperation {
    match kind {
        MajorOpKind::ReviveSandbox => ReopenOperation::Revive,
        MajorOpKind::UpdateSandboxImage => ReopenOperation::Update,
        _ => ReopenOperation::Other,
    }
}

// formal: blocked — Identify the current batch through its persisted lease and supervisor key. | legacy Sandbox and DeterministicKeyTree String key construction | reopen_action selects the allowed key leg. | retained_reopen_retries_the_admitted_key_across_takeover
pub fn belongs_to_sandbox_reopen(sandbox: &Sandbox, runtime_operation: &str, fence: u64) -> bool {
    sandbox
        .operation_lease()
        .filter(|lease| lease.op_fence == fence)
        .is_some_and(|lease| {
            reopen_action(
                operation(lease.op_kind),
                lease.phase == OpExecPhase::Executing,
            )
            .is_some_and(|action| {
                lease
                    .effect_keys(sandbox.id.as_str())
                    .supervisor_operation_key(action)
                    .as_str()
                    == runtime_operation
            })
        })
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct RetainedAgentPosition {
    pub id: AgentId,
    pub owner: SubjectId,
    pub workspace_id: WorkspaceId,
    pub worktree_id: WorktreeId,
    pub revision: u64,
    pub conversation_id: String,
    pub last_seq: u64,
    pub runtime_generation: Option<u64>,
}

impl RetainedAgentPosition {
    // formal: blocked — Compare every stored Agent coordinate and its original conversation position. | legacy Agent, IDs and owned String fields | Project all eight fields to reopen_position_matches. | retained_publication_preserves_the_original_conversation_and_output_position
    pub fn matches(&self, current: &Agent) -> bool {
        reopen_position_matches(
            ReopenPosition {
                agent_id: self.id.as_str(),
                owner: self.owner.as_str(),
                workspace: self.workspace_id.as_str(),
                worktree: self.worktree_id.as_str(),
                revision: self.revision,
                conversation: Some(&self.conversation_id),
                sequence: self.last_seq,
                generation: self.runtime_generation,
            },
            ReopenPosition {
                agent_id: current.id.as_str(),
                owner: current.owner.as_str(),
                workspace: current.workspace_id.as_str(),
                worktree: current.worktree_id.as_str(),
                revision: current.revision,
                conversation: current.conversation.conversation_id.as_deref(),
                sequence: current.conversation.last_seq,
                generation: current.conversation.runtime_generation,
            },
        )
    }
}

pub struct ReopenAuthority<'a> {
    pub lease: &'a ActiveOpLease,
    pub originating_fence: u64,
    pub owner_epoch: u64,
    pub runtime: RuntimeIdentity,
    pub attempt: ReopenAttempt,
    pub now_ms: i64,
}

pub struct RetainedReopenBatch {
    pub(super) request: RestoreAndReopenBatchRequest,
    pub(super) positions: Vec<RetainedAgentPosition>,
    pub(super) lease: ActiveOpLease,
    pub(super) owner_epoch: u64,
    pub(super) attempt: ReopenAttempt,
}

impl RetainedReopenBatch {
    #[expect(
        clippy::result_large_err,
        reason = "Preserve the legacy adapter contract"
    )]
    // formal: blocked — Construct the original retained batch and its Agent positions. | legacy Agent, wire DTOs, DeterministicKeyTree and slice sort_by | The proved admission, action, origin and slot checks precede payload construction. | retained_reopen_retries_the_admitted_key_across_takeover
    pub fn new(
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
        let (kind, executing, deadline) = reopen_attempt_policy(attempt, lease.deadline_at_ms);
        if !admits_reopen(ReopenAdmission {
            operation_matches: operation(lease.op_kind) == kind,
            phase_matches: (lease.phase == OpExecPhase::Executing) == executing,
            now_ms,
            lease_until_ms: lease.lease_until_ms,
            attempt_deadline_ms: deadline,
            owner_epoch,
            sandbox_id: &runtime.sandbox_id,
            generation: runtime.generation,
            boot_id: runtime.boot_id.as_bytes(),
            home_valid: layer3_adapter::valid_home_identity(&runtime.home_identity),
        }) {
            return Err(AdapterError::Rejected(
                "retained reopen requires live operation and runtime authority".into(),
            ));
        }
        let action = reopen_action(kind, executing).expect("qualified reopen operation");
        let op_key = lease
            .effect_keys(&runtime.sandbox_id)
            .supervisor_operation_key(action);
        let requested_key =
            DeterministicKeyTree::new(&runtime.sandbox_id, &lease.op_id, originating_fence)
                .supervisor_operation_key(action);
        if !reopen_origin_matches(originating_fence, op_key.as_str(), requested_key.as_str()) {
            return Err(AdapterError::Rejected(
                "retained reopen has a different originating fence".into(),
            ));
        }

        slots.sort_by(|(left, _), (right, _)| left.id.cmp(&right.id));
        let mut positions = Vec::with_capacity(slots.len());
        for (agent, plan) in &slots {
            let conversation_id = plan.conversation_id.0.as_ref();
            if !admits_reopen_slot(
                ReopenSlot {
                    sandbox_id: agent.sandbox_id.as_str(),
                    agent_id: agent.id.as_str(),
                    paused: agent.status == AgentStatus::Paused,
                    conversation: agent.conversation.conversation_id.as_deref(),
                },
                &runtime.sandbox_id,
                plan.agent_id.as_str(),
                conversation_id,
                positions
                    .last()
                    .map(|prior: &RetainedAgentPosition| prior.id.as_str()),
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

    // formal: no decision — Borrow the sealed batch wire request.
    pub fn request(&self) -> &RestoreAndReopenBatchRequest {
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

    #[expect(
        clippy::result_large_err,
        reason = "Exercise the original adapter result"
    )]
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

    #[test]
    fn retained_publication_preserves_the_original_conversation_and_output_position() {
        use layer3_adapter::wire::v4::{AgentProcessPlan, AgentReopenOutcome, Reopened};
        use layer3_adapter::{AgentSlot, ConversationId, RuntimeHandle};

        let agent = agent_fixture();
        let lease = lease(MajorOpKind::ReviveSandbox);
        let mut current = authority(&lease);
        current.runtime.sandbox_id = agent.sandbox_id.to_string();
        let original = agent.conversation.conversation_id.clone().unwrap();
        let slot = AgentSlot::new(agent.id.to_string());
        let prepare = || {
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
        let admitted = prepare();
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
        assert_eq!(attachment.runtime, runtime);
        assert_eq!(attachment.slot, slot);
        assert_eq!(attachment.authority_fence, receipt.authority_fence);
        assert_eq!(attachment.boot_id, current.runtime.boot_id);
        assert_eq!(attachment.rt_op_id, receipt.receipt.rt_op_id);
        assert_eq!(attachment.conversation_id.0.as_ref(), original);
        assert_eq!(attachment.stream_id, None);

        assert!(prepare()
            .dispatched_fixture(runtime.clone(), receipt.clone())
            .verify_publication(
                &current,
                &RuntimeHandle::new("different-persisted-handle"),
                std::slice::from_ref(&agent),
            )
            .is_err());
        let mut advanced = agent.clone();
        advanced.conversation.last_seq += 1;
        assert!(prepare()
            .dispatched_fixture(runtime.clone(), receipt.clone())
            .verify_publication(&current, &runtime, &[advanced])
            .is_err());
        assert!(prepare()
            .dispatched_fixture(runtime.clone(), receipt.clone())
            .verify_publication(&current, &runtime, &[])
            .is_err());

        receipt.receipt.agents[0] = AgentReopenOutcome::Reopened(Reopened {
            agent_id: slot.clone(),
            conversation_id: ConversationId::new("replacement-conversation"),
        });
        assert!(prepare()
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

    fn agent_fixture() -> Agent {
        use layer2_core::profiles::{
            AgentProfileContent, AgentProfileSnapshot, PermissionLevel, ThinkingEffort,
        };
        use layer2_core::sandbox::{AgentOrigin, AgentWorkState, ConversationState};
        use layer2_core::{AgentProfileId, RuntimeCapabilities, RuntimeCapability, SandboxId};

        let at = "2026-09-05T00:00:00Z";
        Agent {
            id: AgentId("agent-original".into()),
            owner: SubjectId("owner".into()),
            worktree_id: WorktreeId("worktree-original".into()),
            workspace_id: WorkspaceId("workspace-original".into()),
            sandbox_id: SandboxId("sbx_retained".into()),
            creation_key: "reopen-test".into(),
            creation_fingerprint: "f".repeat(64),
            profile: AgentProfileSnapshot {
                id: AgentProfileId("agent-profile".into()),
                revision: 1,
                digest: "d".repeat(64),
                content: AgentProfileContent {
                    isolated_agent: false,
                    model: None,
                    thinking_effort: ThinkingEffort::Medium,
                    permission_level: PermissionLevel::Guarded,
                    skills: Vec::new(),
                    system_prompt: String::new(),
                },
            },
            capabilities: RuntimeCapabilities::new([RuntimeCapability::Conversation]),
            status: AgentStatus::Paused,
            conversation: ConversationState {
                observations: Default::default(),
                settings: None,
                preferences: Default::default(),
                managed_guidance_revision: 0,
                conversation_id: Some("conversation-lifecycle-queue".into()),
                runtime_generation: Some(3),
                last_seq: 33,
                turn_timeout: None,
                first_message: None,
                active_turn: None,
                operation: None,
                queued_messages: Vec::new(),
            },
            work: AgentWorkState::settled(at.into()),
            failure: None,
            title: None,
            created_at: at.into(),
            updated_at: at.into(),
            ready_at: Some(at.into()),
            stopped_at: None,
            requested_stop_reason: None,
            stop_reason: None,
            deleted_at: None,
            origin: AgentOrigin::Manual,
            revision: 1,
        }
    }
}
