use super::*;
use crate::sandbox::agent_worker::support::effects::AgentOperationClaim;
use crate::sandbox::agent_worker::support::lifecycle_failure::{
    confirm_startup_readback, purge_refusal, startup_origin_predicate,
};
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, OperationResource, QuiescenceTarget, RollbackCause,
};
use cma_am_mongo_primitives::transactions::CommitResolution;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, AgentStatus, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use layer3_adapter::wire::v4::{
    MutationProvenance, OpenAgentCompleteReceipt, OpenAgentCompleteResponse,
    PreparedAgentResources, PurgeAgentSlotReceipt, PurgeAgentSlotResponse, RuntimeIdentity,
    WorktreeTarget,
};
use layer3_adapter::{AgentSlot, ConversationId};
use mongodb::bson::{doc, Bson};

#[test]
fn startup_write_readback_requires_a_committed_witness_under_current_scope() {
    assert_eq!(
        confirm_startup_readback(CommitResolution::Committed, true, ()),
        Ok(Confirmed::Replayed(()))
    );
    assert_eq!(
        confirm_startup_readback(CommitResolution::Committed, false, ()),
        Ok(Confirmed::Superseded)
    );
    let error = || mongodb::error::Error::custom("fixture readback error");
    for resolution in [
        CommitResolution::Retry(error()),
        CommitResolution::Unknown(error()),
        CommitResolution::Failed(error()),
    ] {
        assert!(matches!(
            confirm_startup_readback(resolution, true, RollbackCause::Deadline),
            Err(SandboxStoreError::Unavailable(_))
        ));
    }
}

#[test]
fn startup_purge_distinguishes_lost_authority_from_missing_proof() {
    use layer3_adapter::AdapterError;

    assert!(matches!(
        purge_refusal(AdapterError::StaleFence { current_fence: 3 }),
        Some(Confirmed::StaleFence)
    ));
    assert!(matches!(
        purge_refusal(AdapterError::AccessRevoked),
        Some(Confirmed::Superseded)
    ));
    assert!(purge_refusal(AdapterError::Unavailable("fixture".into())).is_none());
}

#[test]
fn startup_mutation_pins_the_origin_across_successive_custody_fences() {
    let lease = scoped_start_claim().context.lease;
    assert_eq!(
        startup_origin_predicate(&lease).unwrap(),
        Bson::Document(doc! {"$exists": false})
    );
    let first = lease.take_over("second-member".into(), 200).unwrap();
    let second = first.take_over("third-member".into(), 300).unwrap();
    let origin = startup_origin_predicate(&second).unwrap().as_i64();
    assert_eq!(origin, Some(i64::try_from(lease.op_fence).unwrap()));
    assert_ne!(origin, Some(i64::try_from(first.op_fence).unwrap()));
    assert_ne!(origin, Some(i64::try_from(second.op_fence).unwrap()));
}

fn scoped_start_claim() -> AgentOperationClaim {
    AgentOperationClaim {
        startup: None,
        context: OperationContext {
            sandbox_id: SandboxId("sandbox-fixture".into()),
            resource: OperationResource::Agent("agent-fixture".into()),
            lease: ActiveOpLease::successor(
                None,
                "operation-fixture".into(),
                MajorOpKind::StartAgent,
                "member-a".into(),
                100,
            )
            .unwrap(),
            owner_epoch: 1,
            runtime_generation: 3,
            attempt: 0,
            quiescence_target: QuiescenceTarget::AgentSlot {
                runtime_id: "runtime-fixture".into(),
                boot_id: "boot-fixture".into(),
                slot: "agent-fixture".into(),
                authority_fence: 9,
            },
        },
        status: AgentStatus::Starting,
        owner: SubjectId("owner-fixture".into()),
        workspace_id: WorkspaceId("workspace-fixture".into()),
        worktree_id: WorktreeId("worktree-fixture".into()),
        worktree: WorktreeTarget {
            workspace: "workspace".into(),
            name: "worktree".into(),
        },
        home_identity: "home-fixture".into(),
    }
}

#[test]
fn scoped_worker_preserves_the_open_key_across_custody_and_rejects_old_receipts() {
    let mut claim = scoped_start_claim();
    let key = claim
        .context
        .keys()
        .supervisor_operation_key("open_agent_complete");
    let expected = PreparedAgentResources {
        agent_id: AgentSlot::new("agent-fixture"),
        worktree_path: "/home/cma/workspace/.worktrees/worktree".into(),
        branch: format!("cma/worktree-{}", key.as_str()),
        base_commit: "a".repeat(40),
        home: "/home/cma/.cma/agents/agent-fixture/home".into(),
    };
    let open_request_sha256 = "d".repeat(64);
    let original = OpenAgentCompleteResponse::new(
        9,
        OpenAgentCompleteReceipt {
            rt_op_id: key.as_str().into(),
            resources: expected.clone(),
            conversation_id: ConversationId::new("conversation-fixture"),
        },
    );
    assert!(claim
        .verify_open_reply(original.clone(), &expected, 1, &open_request_sha256)
        .is_ok());
    claim.context.lease = claim
        .context
        .lease
        .take_over("member-b".into(), 6_000)
        .unwrap();
    assert_eq!(claim.context.lease.deadline_at_ms, 60_100);
    let QuiescenceTarget::AgentSlot {
        authority_fence, ..
    } = &mut claim.context.quiescence_target
    else {
        panic!("expected an Agent slot")
    };
    *authority_fence += 1;
    assert!(claim
        .verify_open_reply(original.clone(), &expected, 1, &open_request_sha256)
        .is_err());
    let replay = OpenAgentCompleteResponse::new(10, original.receipt);
    let verified = claim
        .verify_open_reply(replay.clone(), &expected, 1, &open_request_sha256)
        .unwrap();
    let proof = verified.proof();
    assert_eq!(
        proof.agent_id.as_str(),
        replay.receipt.resources.agent_id.as_str()
    );
    assert_eq!(proof.effect_key, replay.receipt.rt_op_id);
    assert_eq!(proof.open_request_sha256, open_request_sha256);
    assert_eq!(proof.authority_fence, replay.authority_fence);
    assert_eq!(proof.runtime_generation, 1);
    assert_eq!(
        proof.conversation_id.as_str(),
        replay.receipt.conversation_id.0.as_ref()
    );
    assert_eq!(proof.worktree_path, replay.receipt.resources.worktree_path);
    assert_eq!(proof.worktree_branch, replay.receipt.resources.branch);
    assert_eq!(
        proof.worktree_base_commit,
        replay.receipt.resources.base_commit
    );
    for conversation_id in [
        "",
        " leading",
        "trailing ",
        "inner\tcontrol",
        &"a".repeat(513),
    ] {
        let mut incomplete = replay.clone();
        incomplete.receipt.conversation_id = ConversationId::new(conversation_id);
        assert!(claim
            .verify_open_reply(incomplete, &expected, 1, &open_request_sha256)
            .is_err());
    }
    let mutations: [fn(&mut PreparedAgentResources); 5] = [
        |resources| resources.agent_id = AgentSlot::new("another-agent"),
        |resources| resources.worktree_path = "/home/cma/other/.worktrees/worktree".into(),
        |resources| resources.branch = "cma/other".into(),
        |resources| resources.base_commit = "b".repeat(40),
        |resources| resources.home = "/home/cma/.cma/agents/another-agent/home".into(),
    ];
    for mutate in mutations {
        let mut foreign_reply = replay.clone();
        mutate(&mut foreign_reply.receipt.resources);
        assert!(claim
            .verify_open_reply(foreign_reply, &expected, 1, &open_request_sha256)
            .is_err());
    }
}

#[test]
fn scoped_worker_rejects_foreign_mutation_provenance_after_takeover() {
    let mut claim = scoped_start_claim();
    claim.context.lease = claim
        .context
        .lease
        .take_over("member-b".into(), 6_000)
        .unwrap();
    let provenance = MutationProvenance {
        originating_fence: 1,
        runtime: RuntimeIdentity {
            sandbox_id: "sandbox-fixture".into(),
            generation: 3,
            home_identity: "home-fixture".into(),
            boot_id: "boot-fixture".into(),
        },
        workspace_id: Some("workspace-fixture".into()),
    };
    assert!(claim.matches_provenance(&provenance, 10));
    assert!(claim.matches_provenance(&provenance, 11));
    let mutations: [fn(&mut MutationProvenance); 6] = [
        |provenance| provenance.originating_fence = 2,
        |provenance| provenance.runtime.sandbox_id = "another-sandbox".into(),
        |provenance| provenance.runtime.generation += 1,
        |provenance| provenance.runtime.home_identity = "another-home".into(),
        |provenance| provenance.runtime.boot_id = "another-boot".into(),
        |provenance| provenance.workspace_id = Some("another-workspace".into()),
    ];
    for mutate in mutations {
        let mut foreign = provenance.clone();
        mutate(&mut foreign);
        assert!(!claim.matches_provenance(&foreign, 10));
        assert!(!claim.matches_provenance(&foreign, 11));
    }
}

#[test]
fn scoped_worker_requires_exact_purge_receipt_under_newer_authority() {
    let mut claim = scoped_start_claim();
    let rollback = &mut claim.context;
    let reply = PurgeAgentSlotResponse::new(
        10,
        PurgeAgentSlotReceipt {
            rt_op_id: rollback.quiescence_key().as_str().into(),
            slot: AgentSlot::new("agent-fixture"),
        },
    );
    assert!(AgentOperationClaim::verify_purge_reply(rollback, 10, reply.clone()).is_err());
    rollback.lease.phase = OpExecPhase::FencingRollback;
    let proof = AgentOperationClaim::verify_purge_reply(rollback, 10, reply.clone()).unwrap();
    assert!(proof.matches(rollback));

    let old_fence = PurgeAgentSlotResponse::new(9, reply.receipt.clone());
    assert!(AgentOperationClaim::verify_purge_reply(rollback, 9, old_fence).is_err());
    let mut foreign_slot = reply.clone();
    foreign_slot.receipt.slot = AgentSlot::new("another-agent");
    assert!(AgentOperationClaim::verify_purge_reply(rollback, 10, foreign_slot).is_err());
    let mut foreign_action = reply;
    foreign_action.receipt.rt_op_id = "another-action".into();
    assert!(AgentOperationClaim::verify_purge_reply(rollback, 10, foreign_action).is_err());

    rollback.runtime_generation += 1;
    assert!(!proof.matches(rollback));
}

pub(super) const DEPLOYMENT_ID: &str = "lifecycle-test";

pub(super) fn sandbox(id: &SandboxId, owner: SubjectId, stamp: &str) -> Sandbox {
    Sandbox {
        id: id.clone(),
        owner,
        name: format!("research-{id}"),
        origin: SandboxOrigin::Manual,
        profile: SandboxProfileSnapshot {
            id: SandboxProfileId::generate(),
            revision: 1,
            digest: "a".repeat(64),
            always_on: None,
            content: SandboxProfileContent {
                runtime_image: None,
                cpu_millis: 1_000,
                memory_mib: 2_048,
                nyxid_services: vec![ServiceId::new("ornn-api")],
                agent_provider: AgentProvider::Codex,
                model_access: ModelAccess::ChronoaiManaged,
                max_workspaces: 1,
                max_agents_per_workspace: 8,
                workspace_profiles: Vec::new(),
                software_install_commands: Vec::new(),
                environment_variables: Vec::new(),
            },
        },
        status: SandboxStatus::Active,
        failure: None,
        runtime: None,
        credential: SandboxCredentialState {
            source: Default::default(),
            service_grants: Vec::new(),
            service_scope: None,
            reaches: vec![ServiceId::new("ornn-api")],
            key_generation: 3,
            delivered: true,
            current: Some(SandboxCredentialAuthority {
                generation: 3,
                provider_key_id: "provider-key-3".into(),
                provider_state_version: 3,
                issued_at: stamp.into(),
                expires_at: stamp.into(),
                grant_fingerprint: "b".repeat(64),
            }),
            pending: None,
            revoke_debt: Vec::new(),
            sign_in: SandboxSignInState::NotRequired,
        },
        work: SandboxWorkState::new(SandboxWorkStep::None, stamp.into()),
        limits: SandboxLimits {
            max_workspaces: 1,
            max_agents_per_workspace: 8,
        },
        lifecycle: Default::default(),
        last_activity_at: stamp.into(),
        created_at: stamp.into(),
        updated_at: stamp.into(),
        retired_at: None,
        purge_after: None,
        revision: 1,
    }
}

pub(super) fn workspace(
    id: WorkspaceId,
    sandbox_id: SandboxId,
    owner: SubjectId,
    path: String,
    resolved_commit: String,
    stamp: &str,
) -> Workspace {
    Workspace {
        id,
        sandbox_id,
        owner,
        origin: WorkspaceOrigin::Manual,
        profile: WorkspaceProfileSnapshot {
            id: WorkspaceProfileId::generate(),
            revision: 1,
            digest: "c".repeat(64),
            content: WorkspaceProfileContent {
                location: WorkspaceLocation::Directory {
                    name: "project".into(),
                },
                name: "project".into(),
                setup_commands: Vec::new(),
                agent_profiles: Vec::new(),
            },
        },
        name: "project".into(),
        path,
        source: WorkspaceSource::Empty,
        resolved_commit: Some(resolved_commit),
        status: WorkspaceStatus::Ready,
        work: WorkspaceWorkState::new(WorkspaceWorkStep::None, stamp.into()),
        next_worktree_number: 1,
        created_at: stamp.into(),
        ready_at: Some(stamp.into()),
        failed: None,
        removed_at: None,
        revision: 1,
    }
}

pub(super) fn sandbox_spec(sandbox: &Sandbox) -> SandboxSpec {
    SandboxSpec {
        home_volume: sandbox
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.attachment())
            .map(Box::new),
        sandbox_id: sandbox.id.to_string(),
        capacity: SandboxCapacity {
            cpu_millis: sandbox.profile.content.cpu_millis,
            memory_mib: sandbox.profile.content.memory_mib,
        },
        environment: BTreeMap::new(),
        reaches: sandbox
            .credential
            .reaches
            .iter()
            .map(ToString::to_string)
            .collect(),
        own_credential: false,
        created_by: Some(DEPLOYMENT_ID.into()),
        ..SandboxSpec::default()
    }
}

pub(super) fn agent_profile(skills: Vec<SkillRef>) -> AgentProfileSnapshot {
    AgentProfileSnapshot {
        id: AgentProfileId::generate(),
        revision: 1,
        digest: "d".repeat(64),
        content: AgentProfileContent {
            isolated_agent: false,
            model: Some("gpt-test".into()),
            thinking_effort: ThinkingEffort::High,
            permission_level: PermissionLevel::Autonomous,
            skills,
            system_prompt: "Be exact.".into(),
        },
    }
}
