use cma_sandbox_domain::agent_work::{AgentWorkLease, AgentWorkState};
use cma_sandbox_domain::workspace_work::{WorkspaceWorkLease, WorkspaceWorkState};

#[test]
fn ordinary_work_uses_exact_owner_and_last_fence() {
    let mut agent = AgentWorkState::settled("ready".into());
    let mut workspace = WorkspaceWorkState::new("ready".into());
    assert!(!agent.owns("owner", 7));
    assert!(!workspace.owns("owner", 7));
    agent.lease = Some(AgentWorkLease {
        holder: "owner".into(),
        fence: 7,
        expires_at: "until".into(),
    });
    workspace.lease = Some(WorkspaceWorkLease {
        holder: "owner".into(),
        fence: 7,
        expires_at: "until".into(),
    });
    for (holder, fence, expected) in [("owner", 7, true), ("other", 7, false), ("owner", 8, false)]
    {
        assert_eq!(agent.owns(holder, fence), expected);
        assert_eq!(workspace.owns(holder, fence), expected);
    }
    for (next, expected) in [
        (0, None),
        (1, None),
        (2, Some(1)),
        (u64::MAX, Some(u64::MAX - 1)),
    ] {
        workspace.next_fence = next;
        assert_eq!(workspace.last_fence(), expected);
    }
}

#[test]
fn operation_hydration_keeps_exact_record_and_monotone_fence() {
    use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};

    let mut work = AgentWorkState::settled("ready".into());
    let lease = ActiveOpLease::successor(
        None, "operation".into(), MajorOpKind::ReviveSandbox, "holder".into(), 10,
    )
    .unwrap();
    work.hydrate_operation_lease(Some(lease.clone()));
    assert_eq!(work.operation_lease(), Some(&lease));
    assert_eq!(work.operation_fence(), lease.op_fence);
    work.hydrate_operation_fence(lease.op_fence + 1);
    work.hydrate_operation_lease(Some(lease.clone()));
    assert_eq!(work.operation_lease(), Some(&lease));
    work.hydrate_operation_lease(None);
    assert_eq!(work.operation_lease(), None);
    assert_eq!(work.operation_fence(), lease.op_fence + 1);
}

#[test]
fn skill_claim_reserves_next_fence_before_writing() {
    use cma_sandbox_domain::agent_skill_records::{AgentSkillAdmissionOrigin, AgentSkillInstallation};
    use cma_sandbox_domain::profiles::{SkillRef, SkillSource};
    use cma_sandbox_domain::SandboxModelError;
    use cma_types::SkillId;

    let start = "2026-01-02T03:04:05Z";
    let expires = "2026-01-02T03:04:15Z";
    let mut work = AgentWorkState::settled(start.into());
    let mut skill = AgentSkillInstallation::new(SkillRef {
        source: SkillSource::Ornn,
        id: SkillId("skill".into()),
        version: Some("v1".into()),
    });
    skill.origin = Some(AgentSkillAdmissionOrigin {
        operation_id: "install-skill:1".into(),
        originating_fence: 1,
    });
    work.live_skills.push(skill);
    work.next_fence = u64::MAX;
    let previous = work.clone();
    assert_eq!(
        work.claim_skill("owner".into(), start, expires.into()),
        Err(SandboxModelError::invalid_value("agent.work.next_fence")),
    );
    assert_eq!(work, previous);

    work.next_fence = 7;
    assert_eq!(work.claim_skill("owner".into(), start, expires.into()), Ok(7));
    assert_eq!(work.next_fence, 8);
    assert_eq!(
        work.lease,
        Some(AgentWorkLease { holder: "owner".into(), fence: 7, expires_at: expires.into() }),
    );
    assert_eq!(work.live_skills, previous.live_skills);
}

#[test]
fn retry_preserves_refusal_order_and_other_work() {
    use cma_sandbox_domain::SandboxModelError;

    let mut agent = AgentWorkState::settled("old".into());
    agent.attempts = u32::MAX;
    agent.next_fence = 9;
    agent.lease = Some(AgentWorkLease {
        holder: "owner".into(), fence: 7, expires_at: "original expiry".into(),
    });
    let mut workspace = WorkspaceWorkState::new("old".into());
    workspace.attempts = u32::MAX;
    workspace.next_fence = 9;
    workspace.lease = Some(WorkspaceWorkLease {
        holder: "owner".into(), fence: 7, expires_at: "original expiry".into(),
    });

    let original_agent = agent.clone();
    let original_workspace = workspace.clone();
    assert_eq!(
        agent.retry("owner", 6, "new".into()),
        Err(SandboxModelError::invalid_value("agent.work.fence")),
    );
    assert_eq!(
        workspace.retry("owner", 6, "new".into()),
        Err(SandboxModelError::invalid_value("workspace.work.fence")),
    );
    assert_eq!(
        agent.retry("owner", 7, "new".into()),
        Err(SandboxModelError::invalid_value("agent.work.attempts")),
    );
    assert_eq!(
        workspace.retry("owner", 7, "new".into()),
        Err(SandboxModelError::invalid_value("workspace.work.attempts")),
    );
    assert_eq!(agent, original_agent);
    assert_eq!(workspace, original_workspace);

    agent.attempts = 2;
    workspace.attempts = 2;
    assert_eq!(agent.retry("owner", 7, "new".into()), Ok(()));
    assert_eq!(workspace.retry("owner", 7, "new".into()), Ok(()));
    let mut expected_agent = original_agent;
    expected_agent.attempts = 3;
    expected_agent.ready_at = "new".into();
    expected_agent.lease = None;
    let mut expected_workspace = original_workspace;
    expected_workspace.attempts = 3;
    expected_workspace.ready_at = "new".into();
    expected_workspace.lease = None;
    assert_eq!(agent, expected_agent);
    assert_eq!(workspace, expected_workspace);
}

#[test]
fn retained_effects_keep_classification_and_wire_tags() {
    use cma_sandbox_domain::agent_work::{AgentCleanupDebt, AgentEffect, AgentWorkReceipt};
    use serde_json::json;

    for (effect, label, process, opened, retirement_local) in [
        (AgentEffect::AddWorktree, "add_worktree", false, false, true),
        (AgentEffect::MaterializeHome, "materialize_home", false, false, true),
        (AgentEffect::OpenConversation, "open_conversation", true, true, true),
        (AgentEffect::CloseProcess, "close_process", true, false, false),
        (AgentEffect::RemoveHome, "remove_home", false, false, false),
        (AgentEffect::RemoveWorktree, "remove_worktree", false, false, false),
    ] {
        let debt = AgentCleanupDebt {
            effect,
            operation_id: "operation".into(),
            request_sha256: "a".repeat(64),
        };
        let receipt = AgentWorkReceipt {
            effect,
            operation_id: debt.operation_id.clone(),
            request_sha256: debt.request_sha256.clone(),
            completed_at: "2026-01-02T03:04:05Z".into(),
        };
        assert_eq!(receipt.is_process_effect(), process);
        assert_eq!(debt.is_open(), opened);
        assert_eq!(debt.is_retirement_local(), retirement_local);
        let debt_json = serde_json::to_value(&debt).unwrap();
        let receipt_json = serde_json::to_value(&receipt).unwrap();
        assert_eq!(debt_json["step"], json!(label));
        assert_eq!(receipt_json["step"], json!(label));
        assert_eq!(serde_json::from_value::<AgentCleanupDebt>(debt_json).unwrap(), debt);
        assert_eq!(serde_json::from_value::<AgentWorkReceipt>(receipt_json).unwrap(), receipt);
    }
    assert_eq!(
        serde_json::from_value::<AgentEffect>(json!("ensure_process_closed")).unwrap(),
        AgentEffect::CloseProcess,
    );
}

#[test]
fn last_skill_and_custody_control_scheduling() {
    use cma_sandbox_domain::agent_skill_records::{AgentSkillAdmissionOrigin, AgentSkillInstallation};
    use cma_sandbox_domain::agent_skill_status::AgentSkillInstallStatus;
    use cma_sandbox_domain::agent_work::AgentCleanupDebt;
    use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
    use cma_sandbox_domain::profiles::{SkillRef, SkillSource};
    use cma_types::SkillId;

    let at = "2026-01-02T03:04:05Z";
    let early = "2026-01-02T03:04:04Z";
    let late = "2026-01-02T03:04:06Z";
    let mut work = AgentWorkState::settled(at.into());
    assert!(work.is_settled());

    let install = |name: &str| AgentSkillInstallation::new(SkillRef {
        source: SkillSource::Ornn, id: SkillId(name.into()), version: Some("v1".into()),
    });
    work.live_skills.push(install("first"));
    assert!(!work.is_settled());
    assert!(!work.skill_is_due(at));
    let mut last = install("last");
    last.status = AgentSkillInstallStatus::Installed;
    work.live_skills.push(last);
    assert!(work.pending_skill().is_none());
    assert!(work.is_settled());
    let last = work.live_skills.last_mut().unwrap();
    last.status = AgentSkillInstallStatus::Pending;
    last.origin = Some(AgentSkillAdmissionOrigin {
        operation_id: "install-skill:2".into(), originating_fence: 7,
    });
    assert!(std::ptr::eq(work.pending_skill().unwrap(), &work.live_skills[1]));

    assert!(!work.skill_is_due(early));
    assert!(work.skill_is_due(at));
    work.lease = Some(AgentWorkLease {
        holder: "owner".into(), fence: 7, expires_at: late.into(),
    });
    assert!(!work.skill_is_due(at));
    assert!(work.skill_is_due(late));
    let operation = ActiveOpLease::successor(
        None, "operation".into(), MajorOpKind::ReviveSandbox, "holder".into(), 10,
    ).unwrap();
    work.hydrate_operation_lease(Some(operation));
    assert!(!work.skill_is_due(late));
    work.live_skills.clear();
    assert!(!work.is_settled());
    assert!(work.is_settled_except_operation_lease());
    work.cleanup_not_before = Some(String::new());
    assert!(!work.is_settled_except_operation_lease());
    work.cleanup_not_before = None;
    work.cleanup_debt.push(AgentCleanupDebt::open("operation".into(), "a".repeat(64)));
    assert!(!work.is_settled_except_operation_lease());
}

#[test]
fn skill_claim_refuses_before_changing_lease_or_fence() {
    use cma_sandbox_domain::agent_skill_records::{
        AgentSkillAdmissionOrigin, AgentSkillInstallation,
    };
    use cma_sandbox_domain::profiles::{SkillRef, SkillSource};
    use cma_sandbox_domain::SandboxModelError;
    use cma_types::SkillId;

    let at = "2026-01-02T03:04:05Z";
    let later = "2026-01-02T03:04:06Z";
    let until = "2026-01-02T03:04:15Z";
    let mut work = AgentWorkState::settled(at.into());
    work.next_fence = u64::MAX;
    let mut skill = AgentSkillInstallation::new(SkillRef {
        source: SkillSource::Ornn,
        id: SkillId("skill".into()),
        version: Some("v1".into()),
    });
    skill.origin = Some(AgentSkillAdmissionOrigin {
        operation_id: "install-skill:1".into(),
        originating_fence: 1,
    });
    work.live_skills.push(skill);
    let bad_claim = Err(SandboxModelError::invalid_value("agent.work.skill_lease"));
    let before = work.clone();
    for (holder, now, expires) in [
        (" 	", at, until),
        ("holder", "not a timestamp", until),
        ("holder", at, "not a timestamp"),
        ("holder", at, at),
        ("holder", later, at),
    ] {
        assert_eq!(
            work.claim_skill(holder.into(), now, expires.into()),
            bad_claim
        );
        assert_eq!(work, before);
    }
    work.live_skills[0].origin = None;
    let missing_origin = work.clone();
    assert_eq!(
        work.claim_skill("holder".into(), at, until.into()),
        bad_claim
    );
    assert_eq!(work, missing_origin);
    work = before;
    work.next_fence = 4;
    work.lease = Some(AgentWorkLease {
        holder: "previous".into(),
        fence: 3,
        expires_at: later.into(),
    });
    let leased = work.clone();
    assert_eq!(
        work.claim_skill("holder".into(), at, until.into()),
        bad_claim
    );
    assert_eq!(work, leased);
    assert_eq!(
        work.claim_skill("  holder  ".into(), later, until.into()),
        Ok(4)
    );
    assert_eq!(work.next_fence, 5);
    assert_eq!(
        work.lease,
        Some(AgentWorkLease {
            holder: "  holder  ".into(),
            fence: 4,
            expires_at: until.into(),
        }),
    );
}

#[test]
fn runtime_effect_retirement_retains_exact_non_open_rows_only_with_home() {
    use cma_sandbox_domain::agent_work::{
        AgentCleanupDebt, AgentEffect, AgentWorkReceipt, OriginalOpenReceipt,
    };
    use serde_json::json;

    let entries = [
        ("open-first", AgentEffect::OpenConversation),
        ("closed", AgentEffect::CloseProcess),
        ("home-written", AgentEffect::MaterializeHome),
        ("open-last", AgentEffect::OpenConversation),
        ("delete-tree", AgentEffect::RemoveWorktree),
    ];
    let mut initial = AgentWorkState::settled("original-ready".into());
    for (id, effect) in entries {
        initial.receipts.push(AgentWorkReceipt {
            effect,
            operation_id: id.into(),
            request_sha256: "a".repeat(64),
            completed_at: "2026-01-02T03:04:05Z".into(),
        });
        initial.cleanup_debt.push(AgentCleanupDebt {
            effect,
            operation_id: id.into(),
            request_sha256: "b".repeat(64),
        });
    }
    initial.original_open = Some(OriginalOpenReceipt::new(
        "open-first".into(),
        "a".repeat(64),
        "2026-01-02T03:04:05Z".into(),
    ));
    initial.next_fence = 19;
    initial.attempts = 4;
    let mut retained = initial.clone();
    retained.retire_runtime_effects(true);
    let mut expected_retained = initial.clone();
    expected_retained.original_open = None;
    expected_retained.receipts = [1, 2, 4].map(|i| initial.receipts[i].clone()).to_vec();
    expected_retained.cleanup_debt = [1, 2, 4].map(|i| initial.cleanup_debt[i].clone()).to_vec();
    assert_eq!(retained, expected_retained);

    let mut released = initial.clone();
    released.retire_runtime_effects(false);
    let mut expected_released = initial;
    expected_released.original_open = None;
    expected_released.receipts.clear();
    expected_released.cleanup_debt.clear();
    assert_eq!(released, expected_released);

    let mut receipt = serde_json::to_value(&retained.receipts[0]).unwrap();
    let mut debt = serde_json::to_value(&retained.cleanup_debt[0]).unwrap();
    assert_eq!(receipt["step"], json!("close_process"));
    assert_eq!(debt["step"], json!("close_process"));
    receipt["unknown"] = json!("extra");
    debt["unknown"] = json!("extra");
    assert!(serde_json::from_value::<AgentWorkReceipt>(receipt).is_err());
    assert!(serde_json::from_value::<AgentCleanupDebt>(debt).is_err());
}
