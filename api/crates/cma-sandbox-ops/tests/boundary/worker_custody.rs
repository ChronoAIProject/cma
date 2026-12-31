use cma_sandbox_domain::lease::LeaseObservation;
use cma_sandbox_domain::workspace_bootstrap::BootstrapRuntime;
use std::time::{Duration, SystemTime};

use cma_operation_runner::workspace::parent::workspace_parent_operation_matches;
use cma_sandbox_ops::agent_worker::{
    restart_request::{
        restart_request, restart_rollback_request, rollback_target_matches, runtime_identity,
    },
    restart_rules::*,
};
use cma_sandbox_ops::workspace_worker::{authority::*, authority_rules::*};
use layer2_core::profiles::{
    WorkspaceLocation, WorkspaceProfileContent, WorkspaceProfileRef, WorkspaceProfileSnapshot,
};
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
    retirement_archive::RetirementArchiveRequirement,
    store::{AgentRestartSource, AgentRuntimeLineage, AgentStopReceipt},
    Sandbox, SandboxOrigin, SandboxStatus, SandboxStoreError, Workspace, WorkspaceOrigin,
    WorkspaceSource, WorkspaceStatus, WorkspaceWorkLease, WorkspaceWorkState,
};
use layer2_core::{SubjectId, WorkspaceId, WorkspaceProfileId};
use layer3_adapter::{AdapterError, AgentOpenRequest, AgentSlot, RuntimeOptions, RuntimeStatus};

use super::retained_agent_fixture::agent_fixture;

#[test]
fn cleanup_retry_refuses_expiry_equality_and_negative_time() {
    use cma_sandbox_ops::agent_worker::cleanup_retry::same_cleanup_claim;
    use layer2_core::sandbox::AgentStatus;

    let mut claimed = agent_fixture();
    claimed.status = AgentStatus::Deleting;
    let mut lease = ActiveOpLease::successor(
        None,
        "cleanup".into(),
        MajorOpKind::DeleteAgent,
        "worker".into(),
        0,
    )
    .unwrap();
    lease.lease_until_ms = 1;
    claimed.hydrate_operation_lease(Some(lease.clone()));
    let epoch = SystemTime::UNIX_EPOCH;
    let expiry = epoch + Duration::from_millis(1);
    assert!(same_cleanup_claim(&claimed, &claimed, "worker", epoch));
    assert!(!same_cleanup_claim(&claimed, &claimed, "worker", expiry));

    lease.lease_until_ms = -1;
    claimed.hydrate_operation_lease(Some(lease));
    let before_epoch = epoch - Duration::from_millis(2);
    assert!(!same_cleanup_claim(
        &claimed,
        &claimed,
        "worker",
        before_epoch
    ));
}

#[test]
fn cleanup_retries_only_an_exact_current_authority() {
    let mut claimed = agent_fixture();
    claimed.status = layer2_core::sandbox::AgentStatus::Deleting;
    claimed.hydrate_operation_lease(ActiveOpLease::successor(
        None,
        "cleanup".into(),
        MajorOpKind::DeleteAgent,
        "worker".into(),
        0,
    ));
    use cma_sandbox_ops::agent_worker::cleanup_retry::same_cleanup_claim;
    let now = SystemTime::UNIX_EPOCH + Duration::from_millis(1);
    let mut current = claimed.clone();
    current.title = Some("renamed".into());
    current.updated_at = "2026-09-05T00:00:01Z".into();
    current.revision += 1;
    current.conversation.last_seq += 1;
    current.hydrate_operation_lease(claimed.operation_lease().unwrap().renew(1));
    assert!(same_cleanup_claim(&claimed, &current, "worker", now));
    assert!(!same_cleanup_claim(&claimed, &current, "other", now));
    assert!(!same_cleanup_claim(&current, &claimed, "worker", now));

    let mut stale_fence = claimed.clone();
    stale_fence.hydrate_operation_fence(2);
    assert!(!same_cleanup_claim(&stale_fence, &current, "worker", now));

    let mut rolled_back = current.clone();
    let mut lease = rolled_back.operation_lease().unwrap().clone();
    lease.phase = OpExecPhase::FencingRollback;
    rolled_back.hydrate_operation_lease(Some(lease));
    assert!(!same_cleanup_claim(&claimed, &rolled_back, "worker", now));

    let mut raw_origin_changed = current.clone();
    let mut lease = serde_json::to_value(raw_origin_changed.operation_lease().unwrap()).unwrap();
    lease["admitted_fence"] = serde_json::json!(1);
    raw_origin_changed.hydrate_operation_lease(Some(serde_json::from_value(lease).unwrap()));
    assert!(!same_cleanup_claim(
        &claimed,
        &raw_origin_changed,
        "worker",
        now
    ));

    current.work.attempts += 1;
    assert!(!same_cleanup_claim(&claimed, &current, "worker", now));
}

#[test]
fn workspace_effect_deadline_rule() {
    assert_eq!(
        workspace_effect_deadline(OpExecPhase::Executing, i64::MAX),
        Some(i64::MAX as u64)
    );
    assert_eq!(
        workspace_effect_deadline(OpExecPhase::Executing, 0),
        Some(0)
    );
    assert_eq!(workspace_effect_deadline(OpExecPhase::Executing, -1), None);
    assert_eq!(
        workspace_effect_deadline(OpExecPhase::FencingRollback, 1),
        None
    );
}

#[test]
fn workspace_budget_preserves_clock_boundary() {
    assert_eq!(workspace_remaining_budget(3, Ok(2_999_999)), Some((0, 1)));
    assert_eq!(workspace_remaining_budget(3, Ok(3_000_000)), Some((0, 0)));
    assert_eq!(workspace_remaining_budget(3, Ok(3_000_001)), None);
    assert_eq!(
        workspace_remaining_budget(3, Err(997_000_009)),
        Some((1, 9))
    );
    assert_eq!(
        workspace_remaining_budget(0, Err(Duration::MAX.as_nanos())),
        Some((u64::MAX, 999_999_999))
    );
    assert_eq!(
        workspace_remaining_budget(1, Err(Duration::MAX.as_nanos())),
        None
    );
    assert_eq!(workspace_remaining_budget(u64::MAX, Err(u128::MAX)), None);
}

#[test]
fn workspace_claimed_fence_rule() {
    assert_eq!(
        workspace_claimed_fence(Some(("worker", 7)), "worker"),
        Some(7)
    );
    assert_eq!(workspace_claimed_fence(Some(("other", 7)), "worker"), None);
    assert_eq!(workspace_claimed_fence(None, "worker"), None);

    let (sandbox, _) = super::runtime_authority_fixture();
    let mut workspace = workspace_fixture(&sandbox);
    workspace.work.lease = Some(WorkspaceWorkLease {
        holder: "worker".into(),
        fence: 7,
        expires_at: workspace.created_at.clone(),
    });
    assert_eq!(claimed_fence(&workspace, "worker").unwrap(), 7);
    assert!(matches!(
        claimed_fence(&workspace, "other"),
        Err(SandboxStoreError::Conflict)
    ));
}

#[test]
fn workspace_parent_rule() {
    let (mut sandbox, _) = super::runtime_authority_fixture();
    let mut workspace = workspace_fixture(&sandbox);
    sandbox.profile.content.workspace_profiles = vec![
        WorkspaceProfileRef {
            id: WorkspaceProfileId("wkp_other".into()),
            revision: workspace.profile.revision,
        },
        WorkspaceProfileRef {
            id: workspace.profile.id.clone(),
            revision: workspace.profile.revision,
        },
    ];
    workspace.origin = WorkspaceOrigin::SandboxProfile { index: 1 };
    let runtime = BootstrapRuntime {
        high_water: 7,
        binding: Some((Some(7), Some("boot"))),
        home: Some((true, false)),
    };
    fn parent(sandbox: &Sandbox) -> WorkspaceParent<'_> {
        WorkspaceParent {
            bootstrap: sandbox.workspace_bootstrap_parent(),
            capturing_checkpoint: false,
            archive_verified: None,
        }
    }
    let foreign = Workspace {
        owner: SubjectId::new("another-owner"),
        ..workspace.clone()
    };
    assert!(workspace_parent_allows(
        parent(&sandbox),
        workspace.workspace_bootstrap_child(),
        runtime
    ));
    assert!(!workspace_parent_allows(
        parent(&sandbox),
        foreign.workspace_bootstrap_child(),
        runtime
    ));
    assert!(!workspace_parent_allows(
        WorkspaceParent {
            archive_verified: Some(false),
            ..parent(&sandbox)
        },
        workspace.workspace_bootstrap_child(),
        runtime,
    ));
    assert!(!workspace_parent_allows(
        WorkspaceParent {
            capturing_checkpoint: true,
            ..parent(&sandbox)
        },
        workspace.workspace_bootstrap_child(),
        runtime,
    ));
    sandbox.status = SandboxStatus::Provisioning;
    sandbox.origin = SandboxOrigin::Manual;
    assert!(workspace_parent_allows(
        parent(&sandbox),
        workspace.workspace_bootstrap_child(),
        runtime
    ));
}

#[test]
fn workspace_runtime_rule() {
    assert_eq!(
        workspace_runtime_identity(Some(7), 7, Some("boot")),
        Some((7, "boot"))
    );
    assert_eq!(workspace_runtime_identity(Some(6), 7, Some("boot")), None);
    assert_eq!(workspace_runtime_identity(Some(7), 7, Some("")), None);
    assert_eq!(workspace_runtime_identity(Some(7), 7, None), None);
    assert_eq!(workspace_runtime_identity(Some(0), 0, Some("boot")), None);
}

#[test]
fn workspace_parent_operation_rule() {
    let original = ActiveOpLease::successor(
        None,
        "operation".into(),
        MajorOpKind::CreateWorkspace,
        "worker".into(),
        0,
    )
    .unwrap();
    let matches = |observed| workspace_parent_operation_matches(Some(&original), observed);

    assert!(workspace_parent_operation_matches(None, None));
    assert!(matches(Some(&original)));
    assert!(!matches(None));
    assert!(!workspace_parent_operation_matches(None, Some(&original)));

    let mut changed = original.clone();
    changed.deadline_at_ms += 1;
    assert!(!matches(Some(&changed)));

    let mut changed = original.clone();
    changed.op_kind = MajorOpKind::RemoveWorkspace;
    assert!(!matches(Some(&changed)));

    let mut changed = original.clone();
    changed.phase = OpExecPhase::FencingRollback;
    assert!(!matches(Some(&changed)));
}

#[test]
fn agent_restart_fence_rule() {
    let observation = |kind, phase, origin| LeaseObservation {
        id: "restart",
        kind,
        fence: 7,
        owner: "worker",
        until_ms: 20,
        deadline_ms: 30,
        phase,
        origin,
    };
    let executing = |origin| observation(MajorOpKind::RestartAgent, OpExecPhase::Executing, origin);
    assert_eq!(restart_admitted_fences(executing(5)), Some((5, 7)));
    assert_eq!(restart_admitted_fences(executing(7)), Some((7, 7)));
    assert_eq!(restart_admitted_fences(executing(0)), None);
    assert_eq!(restart_admitted_fences(executing(8)), None);
    assert_eq!(
        restart_admitted_fences(observation(
            MajorOpKind::RestartAgent,
            OpExecPhase::FencingRollback,
            5
        )),
        None
    );
    assert_eq!(
        restart_admitted_fences(observation(
            MajorOpKind::StopAgent,
            OpExecPhase::Executing,
            5
        )),
        None
    );
}

#[test]
fn restart_cutoff_rule() {
    assert_eq!(restart_cutoff_ms(45_000, 4_000), 41_000);
    assert_eq!(restart_cutoff_ms(i64::MIN, 4_000), i64::MIN);
    assert_eq!(restart_cutoff_ms(i64::MAX, -1), i64::MAX);
}

#[test]
fn restart_remaining_rule() {
    assert_eq!(restart_remaining_ms(41_000, 40_750), 250);
    assert_eq!(restart_remaining_ms(41_000, 41_000), 0);
    assert_eq!(restart_remaining_ms(41_000, 41_001), 0);
    assert_eq!(restart_remaining_ms(i64::MAX, i64::MIN), i64::MAX as u64);
}

#[test]
fn restart_parents_rule() {
    assert!(restart_parents_ready(true, false, true, true));
    assert!(!restart_parents_ready(true, true, true, true));
    assert!(!restart_parents_ready(true, false, false, true));
    assert!(!restart_parents_ready(true, false, true, false));
}

#[test]
fn restart_rollback_target_rule() {
    let target = || RestartRollbackTarget {
        boot: "boot",
        generation: 8,
        worktree_revision: 4,
        home: "home",
    };
    assert!(restart_rollback_target_matches(
        target(),
        Some((Some("boot"), Some(8))),
        4,
        Some("home")
    ));
    assert!(!restart_rollback_target_matches(
        target(),
        Some((Some("boot"), Some(8))),
        5,
        Some("home")
    ));
    assert!(!restart_rollback_target_matches(
        target(),
        Some((Some("replacement"), Some(8))),
        4,
        Some("home")
    ));
    assert!(!restart_rollback_target_matches(
        target(),
        Some((Some("boot"), Some(8))),
        4,
        None
    ));
}

#[test]
fn restart_stop_fence_rule() {
    assert_eq!(restart_stop_fence(6), Some(7));
    assert_eq!(restart_stop_fence(u64::MAX - 1), Some(u64::MAX));
    assert_eq!(restart_stop_fence(u64::MAX), None);
}

#[test]
fn workspace_effect_budget_uses_the_operation_deadline() {
    let now_ms = i64::try_from(
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap();
    let mut lease = ActiveOpLease::successor(
        None,
        "workspace".into(),
        MajorOpKind::CreateWorkspace,
        "worker".into(),
        now_ms,
    )
    .unwrap();
    lease.deadline_at_ms = now_ms + 60_000;
    lease.lease_until_ms = now_ms + 120_000;
    assert!(workspace_effect_budget(&lease).unwrap() <= Duration::from_secs(60));
    lease.deadline_at_ms = 0;
    assert!(matches!(
        workspace_effect_budget(&lease),
        Err(SandboxStoreError::Conflict)
    ));
    lease.deadline_at_ms = now_ms + 60_000;
    lease.phase = OpExecPhase::FencingRollback;
    assert!(matches!(
        workspace_effect_budget(&lease),
        Err(SandboxStoreError::Conflict)
    ));
}

#[test]
fn workspace_provenance_binds_the_retained_parent() {
    let (mut sandbox, process) = super::runtime_authority_fixture();
    let mut workspace = workspace_fixture(&sandbox);
    let provenance = workspace_mutation_provenance(&workspace, &sandbox, 9).unwrap();
    assert_eq!(provenance.originating_fence, 9);
    assert_eq!(provenance.runtime.sandbox_id, sandbox.id.as_str());
    assert_eq!(provenance.runtime.generation, process.generation);
    assert_eq!(provenance.runtime.home_identity, process.home_identity);
    assert_eq!(provenance.runtime.boot_id, process.boot_id);
    assert!(provenance.workspace_id.is_none());

    let mut released = sandbox.clone();
    released.lifecycle.home.as_mut().unwrap().released = true;
    assert!(matches!(
        workspace_mutation_provenance(&workspace, &released, 9),
        Err(SandboxStoreError::SandboxNotReady)
    ));

    let mut corrupt = sandbox.clone();
    corrupt
        .lifecycle
        .home
        .as_mut()
        .unwrap()
        .receipt
        .as_mut()
        .unwrap()
        .request_sha256 = "0".repeat(64);
    assert!(matches!(
        workspace_mutation_provenance(&workspace, &corrupt, 9),
        Err(SandboxStoreError::Corrupt(_))
    ));

    workspace.owner = SubjectId::new("another-owner");
    sandbox.runtime = None;
    assert!(matches!(
        workspace_mutation_provenance(&workspace, &sandbox, 9),
        Err(SandboxStoreError::Conflict)
    ));
    workspace.owner = sandbox.owner.clone();
    assert!(matches!(
        workspace_mutation_provenance(&workspace, &sandbox, 9),
        Err(SandboxStoreError::SandboxNotReady)
    ));
}

#[test]
fn workspace_provenance_qualifies_the_exact_bootstrap_child() {
    let (mut sandbox, _) = super::runtime_authority_fixture();
    let mut workspace = workspace_fixture(&sandbox);
    sandbox.status = SandboxStatus::Provisioning;
    sandbox.origin = SandboxOrigin::Lifecycle {
        operation_id: "start".into(),
    };
    sandbox.profile.content.workspace_profiles = vec![
        WorkspaceProfileRef {
            id: workspace.profile.id.clone(),
            revision: workspace.profile.revision + 1,
        },
        WorkspaceProfileRef {
            id: workspace.profile.id.clone(),
            revision: workspace.profile.revision,
        },
    ];
    workspace.origin = WorkspaceOrigin::SandboxProfile { index: 1 };
    let mut lease = ActiveOpLease::successor(
        None,
        format!("create:{}", sandbox.id),
        MajorOpKind::ClaimPreparedSandbox,
        "worker".into(),
        0,
    )
    .unwrap();
    sandbox.hydrate_operation_lease(Some(lease.clone()));
    assert_eq!(
        workspace_mutation_provenance(&workspace, &sandbox, 9)
            .unwrap()
            .originating_fence,
        9
    );

    workspace.origin = WorkspaceOrigin::SandboxProfile { index: 0 };
    assert!(matches!(
        workspace_mutation_provenance(&workspace, &sandbox, 9),
        Err(SandboxStoreError::Conflict)
    ));
    workspace.origin = WorkspaceOrigin::SandboxProfile { index: 1 };
    lease.op_id = format!("create:{}-other", sandbox.id);
    sandbox.hydrate_operation_lease(Some(lease));
    assert!(matches!(
        workspace_mutation_provenance(&workspace, &sandbox, 9),
        Err(SandboxStoreError::Conflict)
    ));

    sandbox.status = SandboxStatus::Active;
    sandbox.lifecycle.retirement_archive = Some(RetirementArchiveRequirement {
        format: 1,
        operation_id: "00000000-0000-4000-8000-000000000001".into(),
        plan_sha256: "0".repeat(64),
        source_sha256: "1".repeat(64),
        exclusion_sha256: "2".repeat(64),
        verified: None,
    });
    assert!(matches!(
        workspace_mutation_provenance(&workspace, &sandbox, 9),
        Err(SandboxStoreError::Conflict)
    ));
}

#[test]
fn workspace_parent_operation_preserves_renewal_only() {
    let (mut parent, _) = super::runtime_authority_fixture();
    let mut current = parent.clone();
    assert!(workspace_parent_operation_matches(
        parent.operation_lease(),
        current.operation_lease()
    ));
    let mut lease = ActiveOpLease::successor(
        None,
        "workspace".into(),
        MajorOpKind::CreateWorkspace,
        "worker".into(),
        0,
    )
    .unwrap();
    parent.hydrate_operation_lease(Some(lease.clone()));
    assert!(!workspace_parent_operation_matches(
        parent.operation_lease(),
        current.operation_lease()
    ));
    lease.lease_until_ms += 100;
    current.hydrate_operation_lease(Some(lease.clone()));
    assert!(workspace_parent_operation_matches(
        parent.operation_lease(),
        current.operation_lease()
    ));
    lease.deadline_at_ms += 1;
    current.hydrate_operation_lease(Some(lease));
    assert!(!workspace_parent_operation_matches(
        parent.operation_lease(),
        current.operation_lease()
    ));
}

#[test]
fn restart_request_preserves_the_admitted_source() {
    let (sandbox, status) = super::runtime_authority_fixture();
    let mut agent = agent_fixture();
    agent.sandbox_id = sandbox.id;
    let source = restart_source(&status);
    let original = ActiveOpLease::successor(
        None,
        "restart".into(),
        MajorOpKind::RestartAgent,
        "worker".into(),
        1,
    )
    .unwrap();
    let lease = original.take_over("second-worker".into(), 2).unwrap();
    let open = AgentOpenRequest::new(
        "fixture-open",
        RuntimeOptions {
            working_directory: "/home/cma/project/.worktrees/worktree-original".into(),
            home_directory: "/home/cma/.cma/agents/agent-original/home".into(),
            slot: AgentSlot::new(agent.id.as_str()),
            ..RuntimeOptions::default()
        },
        Some(source.conversation_id.clone()),
    );
    let request = restart_request(&agent, &source, &lease, &open).unwrap();
    assert_eq!(request.authority_fence, 2);
    assert_eq!(
        request.request.agent.agent_id,
        AgentSlot::new(agent.id.as_str())
    );
    assert_eq!(
        request.request.agent.conversation_id.0.as_ref(),
        "original-conversation"
    );
    assert_eq!(
        request.request.rt_op_id,
        original
            .effect_keys(agent.id.as_str())
            .supervisor_operation_key("restart_agent")
            .as_str()
    );
    let provenance = request.provenance.unwrap();
    assert_eq!(provenance.originating_fence, 1);
    assert_eq!(provenance.runtime.boot_id, status.boot_id);
    assert_eq!(provenance.runtime.home_identity, status.home_identity);
    assert_eq!(
        provenance.workspace_id.as_deref(),
        Some(agent.workspace_id.as_str())
    );

    let pin = runtime_identity(source.runtime());
    let stop = restart_rollback_request(&agent, &lease, pin.clone()).unwrap();
    assert_eq!(stop.authority_fence, 3);
    assert_eq!(stop.request.slot, AgentSlot::new(agent.id.as_str()));
    assert_eq!(
        stop.request.rt_op_id,
        original
            .effect_keys(agent.id.as_str())
            .supervisor_operation_key("restart_rollback_stop")
            .as_str()
    );
    assert_eq!(stop.provenance.unwrap().runtime, pin);
    let mut foreign = lease.clone();
    foreign.op_kind = MajorOpKind::StopAgent;
    assert_eq!(
        restart_request(&agent, &source, &foreign, &open).err(),
        Some(AdapterError::Rejected(
            "invalid admitted Agent Restart fence".into()
        ))
    );
    let mut rolled_back = lease;
    rolled_back.phase = OpExecPhase::FencingRollback;
    assert_eq!(
        restart_request(&agent, &source, &rolled_back, &open).err(),
        Some(AdapterError::Rejected(
            "invalid admitted Agent Restart fence".into()
        ))
    );
}

#[test]
fn restart_rollback_uses_only_the_original_boot() {
    let (mut sandbox, status) = super::runtime_authority_fixture();
    let source = restart_source(&status);
    let pin = runtime_identity(source.runtime());
    assert!(rollback_target_matches(&sandbox, 4, &source, &pin));
    assert!(!rollback_target_matches(&sandbox, 5, &source, &pin));
    sandbox.runtime.as_mut().unwrap().boot_id = Some("b".repeat(32));
    assert!(!rollback_target_matches(&sandbox, 4, &source, &pin));
}

fn restart_source(process: &RuntimeStatus) -> AgentRestartSource {
    let runtime = AgentRuntimeLineage {
        sandbox_id: layer2_core::SandboxId(process.sandbox_id.clone()),
        generation: process.generation,
        home_identity: process.home_identity.clone(),
        boot_id: process.boot_id.clone(),
    };
    AgentRestartSource {
        conversation_id: "original-conversation".into(),
        stop: AgentStopReceipt {
            agent_id: layer2_core::AgentId("agent-original".into()),
            workspace_id: WorkspaceId("workspace-original".into()),
            runtime: AgentRuntimeLineage {
                boot_id: "c".repeat(32),
                ..runtime.clone()
            },
            operation_id: "original-stop".into(),
            originating_fence: 1,
            completed_at: "2026-09-05T00:00:00Z".into(),
        },
        qualified_runtime: Some(runtime),
        worktree_revision: 4,
        workspace_revision: 3,
        sandbox_revision: 2,
    }
}

pub(super) fn workspace_fixture(sandbox: &Sandbox) -> Workspace {
    let at = "2026-09-05T00:00:00Z";
    Workspace {
        id: WorkspaceId("workspace-original".into()),
        sandbox_id: sandbox.id.clone(),
        owner: sandbox.owner.clone(),
        origin: WorkspaceOrigin::Manual,
        profile: WorkspaceProfileSnapshot {
            id: WorkspaceProfileId("workspace-profile".into()),
            revision: 1,
            digest: "d".repeat(64),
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
        path: "/home/cma/project".into(),
        source: WorkspaceSource::Empty,
        resolved_commit: None,
        status: WorkspaceStatus::Preparing,
        work: WorkspaceWorkState::new(at.into()),
        next_worktree_number: 1,
        created_at: at.into(),
        ready_at: None,
        failed: None,
        removed_at: None,
        revision: 1,
    }
}
