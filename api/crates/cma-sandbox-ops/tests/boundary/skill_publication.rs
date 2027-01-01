use std::time::{Duration, SystemTime};

use cma_sandbox_ops::agent_worker::{
    skill_publication::{current_skill_fence, same_skill_claim, SkillPublicationParents},
    skill_publication_rules::{
        has_required_skill_authority, matches_skill_authority, retries_skill_publication,
    },
};
use layer2_core::profiles::{SkillRef, SkillSource};
use layer2_core::sandbox::{
    agent_live_skills::AgentSkillAdmissionOrigin, Agent, AgentSkillInstallation, AgentStatus,
    AgentWorkLease, ResolvedAgentSkill, Worktree, WorktreeStatus,
};

use super::{
    retained_agent_fixture::agent_fixture, runtime_authority_fixture,
    worker_custody::workspace_fixture,
};

#[test]
fn skill_parents_allow_bookkeeping_and_refuse_displacement() {
    let agent = agent_fixture();
    let (sandbox, _) = runtime_authority_fixture();
    let workspace = workspace_fixture(&sandbox);
    let worktree = Worktree {
        id: agent.worktree_id.clone(),
        workspace_id: workspace.id.clone(),
        sandbox_id: sandbox.id.clone(),
        owner: workspace.owner.clone(),
        name: "worktree-original".into(),
        path: "/home/cma/project/.worktrees/worktree-original".into(),
        branch: "agent/worktree-original".into(),
        base_commit: "b".repeat(40),
        status: WorktreeStatus::Ready,
        agent_id: Some(agent.id),
        revision: 3,
    };
    let original = SkillPublicationParents {
        sandbox,
        workspace,
        worktree,
    };
    let mut progress = original.clone();
    progress.sandbox.revision += 2;
    progress.sandbox.updated_at = "2026-09-05T00:00:04Z".into();
    progress.sandbox.last_activity_at = "2026-09-05T00:00:04Z".into();
    progress.workspace.revision += 1;
    progress.workspace.next_worktree_number += 2;
    progress.worktree.revision += 1;
    assert!(original.compatible(&progress, true));
    assert!(!original.compatible(&progress, false));
    assert!(!progress.compatible(&original, true));

    progress.sandbox.runtime.as_mut().unwrap().boot_id = Some("b".repeat(32));
    assert!(!original.compatible(&progress, true));
}

#[test]
fn skill_claim_requires_the_current_holder_and_live_lease() {
    let mut agent = pending_agent();
    let deadline = lease_deadline();
    assert_eq!(
        current_skill_fence(&agent, "worker", deadline - Duration::from_millis(1)),
        Some(7)
    );
    assert_eq!(current_skill_fence(&agent, "worker", deadline), None);
    assert_eq!(
        current_skill_fence(&agent, "other", deadline - Duration::from_secs(1)),
        None
    );
    agent.status = AgentStatus::Working;
    assert_eq!(
        current_skill_fence(&agent, "worker", deadline - Duration::from_secs(1)),
        None
    );
}

#[test]
fn skill_result_requires_captured_intent_and_versioned_progress() {
    let original = pending_agent();
    let mut current = original.clone();
    let now = lease_deadline() - Duration::from_secs(1);
    assert!(same_skill_claim(&original, &current, "worker", now));
    current.conversation.last_seq += 1;
    assert!(!same_skill_claim(&original, &current, "worker", now));
    current.revision += 1;
    assert!(same_skill_claim(&original, &current, "worker", now));
    current.conversation.preferences.title = Some("Changed title".into());
    assert!(!same_skill_claim(&original, &current, "worker", now));
    current.conversation.preferences.revision += 1;
    assert!(same_skill_claim(&original, &current, "worker", now));
    current
        .work
        .live_skills
        .last_mut()
        .unwrap()
        .material
        .as_mut()
        .unwrap()
        .archive_sha256 = "b".repeat(64);
    assert!(!same_skill_claim(&original, &current, "worker", now));
}

#[test]
fn skill_dispatch_requires_the_original_live_authority() {
    assert!(has_required_skill_authority(false, false));
    assert!(has_required_skill_authority(true, true));
    assert!(!has_required_skill_authority(true, false));
    assert!(matches_skill_authority("agent-one", "agent-one"));
    assert!(!matches_skill_authority("agent-one", "agent-two"));
}

#[test]
fn only_the_bounded_skill_publication_attempts_are_retried() {
    assert!(retries_skill_publication(0, 8));
    assert!(retries_skill_publication(6, 8));
    assert!(!retries_skill_publication(7, 8));
    assert!(!retries_skill_publication(usize::MAX, 8));
}

fn pending_agent() -> Agent {
    let mut agent = agent_fixture();
    agent.status = AgentStatus::Ready;
    agent.work.lease = Some(AgentWorkLease {
        holder: "worker".into(),
        fence: 7,
        expires_at: "2026-09-05T00:00:30Z".into(),
    });
    let mut pending = AgentSkillInstallation::new(SkillRef {
        source: SkillSource::Ornn,
        id: layer2_core::SkillId("skill-original".into()),
        version: Some("1.2".into()),
    });
    pending.material = Some(ResolvedAgentSkill {
        source: pending.reference.source,
        id: pending.reference.id.clone(),
        name: None,
        version: "1.2".into(),
        archive_sha256: "a".repeat(64),
    });
    pending.origin = Some(AgentSkillAdmissionOrigin {
        operation_id: "install-skill:1".into(),
        originating_fence: 4,
    });
    agent.work.live_skills.push(pending);
    agent
}

fn lease_deadline() -> SystemTime {
    SystemTime::UNIX_EPOCH
        + Duration::from_secs(layer2_core::seconds_from_rfc3339("2026-09-05T00:00:30Z").unwrap())
}

#[test]
fn live_skill_result_defers_only_a_known_conflict() {
    use cma_sandbox_ops::agent_worker::live_skill_publication::retry_skill_publication;
    use layer2_core::sandbox::store::SandboxStoreError;

    let conflict = Err(SandboxStoreError::Conflict);
    assert!(retry_skill_publication(&conflict, 0));
    assert!(retry_skill_publication(&conflict, 6));
    assert!(!retry_skill_publication(&conflict, 7));
    assert!(!retry_skill_publication(&conflict, usize::MAX));
    assert!(!retry_skill_publication(&Ok(()), 0));
    for error in super::retained_control::sandbox_store_errors_except_conflict() {
        assert!(!retry_skill_publication(&Err(error), 0));
    }
}

#[tokio::test(start_paused = true)]
async fn live_skill_result_keeps_the_later_timestamp() {
    use cma_sandbox_ops::agent_worker::live_skill_publication::publication_time;
    use layer2_core::sandbox::store::SandboxStoreError;

    let recorded = "2026-09-05T00:00:00Z";
    let stamp = SystemTime::UNIX_EPOCH
        + Duration::from_secs(layer2_core::seconds_from_rfc3339(recorded).unwrap());
    let start = tokio::time::Instant::now();
    let one = Duration::from_millis(1);
    assert_eq!(publication_time(stamp - one, start, recorded), Ok(stamp));
    assert_eq!(publication_time(stamp, start, recorded), Ok(stamp));
    assert_eq!(
        publication_time(stamp + one, start, recorded),
        Ok(stamp + one)
    );
    tokio::time::advance(one).await;
    assert_eq!(publication_time(stamp, start, recorded), Ok(stamp + one));
    assert_eq!(
        publication_time(stamp, start, "invalid"),
        Err(SandboxStoreError::Corrupt(
            "invalid agent update time".into()
        ))
    );
}

#[tokio::test]
async fn live_skill_result_checks_original_claim_and_parent() {
    use cma_sandbox_ops::agent_worker::{
        live_skill_publication::SkillPublication, support::AgentContext,
    };
    use layer2_core::sandbox::{
        store::{InMemorySandboxStore, SandboxStoreError},
        WorkspaceStatus,
    };
    use layer3_adapter::RuntimeHandle;

    let mut agent = pending_agent();
    let (sandbox, _) = runtime_authority_fixture();
    let mut workspace = workspace_fixture(&sandbox);
    workspace.status = WorkspaceStatus::Ready;
    workspace.resolved_commit = Some("b".repeat(40));
    agent.sandbox_id = sandbox.id.clone();
    agent.workspace_id = workspace.id.clone();
    agent.owner = sandbox.owner.clone();
    agent.conversation.runtime_generation = Some(1);
    let worktree = Worktree {
        id: agent.worktree_id.clone(),
        workspace_id: workspace.id.clone(),
        sandbox_id: sandbox.id.clone(),
        owner: sandbox.owner.clone(),
        name: "worktree-original".into(),
        path: format!("{}/.worktrees/worktree-original", workspace.path),
        branch: "cma/worktree-original".into(),
        base_commit: "b".repeat(40),
        status: WorktreeStatus::Ready,
        agent_id: Some(agent.id.clone()),
        revision: 1,
    };
    let mut context = AgentContext {
        sandbox,
        workspace,
        worktree,
        runtime: RuntimeHandle::new("runtime-old"),
        runtime_status: None,
    };

    let observed = SkillPublication::capture(&agent, &context).unwrap();
    let store = InMemorySandboxStore::default();
    let now = lease_deadline() - Duration::from_secs(1);
    assert_eq!(
        observed.confirm(&store, true, "worker", now).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        observed.confirm(&store, false, "worker", now).await,
        Err(SandboxStoreError::NotFound)
    );
    let outcome = observed
        .publish(
            &store,
            false,
            "worker",
            now,
            |_, _, _| -> std::future::Ready<Result<(), SandboxStoreError>> {
                panic!("a missing Agent must never publish");
            },
        )
        .await;
    assert_eq!(outcome, Err(SandboxStoreError::NotFound));

    context.worktree.agent_id = None;
    assert!(matches!(
        SkillPublication::capture(&agent, &context),
        Err(SandboxStoreError::Conflict)
    ));
}

#[test]
fn live_install_requires_a_covered_original_fence() {
    use cma_sandbox_ops::agent_worker::skill_publication_rules::live_skill_origin_is_current;
    assert!(live_skill_origin_is_current("install-skill", 7, 7));
    assert!(live_skill_origin_is_current("install-skill", 4, 7));
    assert!(!live_skill_origin_is_current("", 7, 7));
    assert!(!live_skill_origin_is_current("install-skill", 0, 7));
    assert!(!live_skill_origin_is_current("install-skill", 8, 7));
}

#[test]
fn live_install_requires_the_exact_requested_release() {
    use cma_sandbox_ops::agent_worker::skill_publication_rules::live_skill_release_matches;
    assert!(live_skill_release_matches(Some("1.2"), Some("1.2")));
    assert!(!live_skill_release_matches(Some("1.2"), Some("1.2.1")));
    assert!(!live_skill_release_matches(None, Some("1.2")));
    assert!(!live_skill_release_matches(Some("1.2"), None));
    assert!(!live_skill_release_matches(None, None));
}

#[test]
fn live_install_parents_preserve_restored_readiness() {
    use cma_sandbox_domain::status::{SandboxStatus, WorkspaceStatus};
    use cma_sandbox_ops::agent_worker::skill_publication_rules::{
        live_skill_needs_restored, live_skill_parents_ready,
    };

    let active = SandboxStatus::Active;
    let paused = SandboxStatus::Paused;
    let workspace = WorkspaceStatus::Ready;
    let worktree = WorktreeStatus::Ready;
    assert!(!live_skill_needs_restored(active));
    assert!(live_skill_needs_restored(paused));
    assert!(live_skill_parents_ready(active, None, true, workspace, worktree));
    assert!(live_skill_parents_ready(paused, Some(true), true, workspace, worktree));
    assert!(!live_skill_parents_ready(paused, Some(false), true, workspace, worktree));
    assert!(!live_skill_parents_ready(active, None, false, workspace, worktree));
    assert!(!live_skill_parents_ready(active, None, true, WorkspaceStatus::Preparing, worktree));
    assert!(!live_skill_parents_ready(active, None, true, workspace, WorktreeStatus::Creating));
}

#[test]
fn live_install_requires_the_exact_runtime_binding() {
    use cma_sandbox_ops::agent_worker::skill_publication_rules::live_skill_runtime;

    assert_eq!(live_skill_runtime(Some(("runtime", Some(7), Some("boot"))), "runtime"), Some((7, "boot")));
    assert_eq!(live_skill_runtime(Some(("other", Some(7), Some("boot"))), "runtime"), None);
    assert_eq!(live_skill_runtime(Some(("runtime", Some(0), Some("boot"))), "runtime"), None);
    assert_eq!(live_skill_runtime(Some(("runtime", None, Some("boot"))), "runtime"), None);
    assert_eq!(live_skill_runtime(Some(("runtime", Some(7), None)), "runtime"), None);
    assert_eq!(live_skill_runtime(None, "runtime"), None);
}

#[test]
fn live_install_requires_the_exact_reply_envelope() {
    use cma_sandbox_ops::agent_worker::skill_publication_rules::live_skill_reply_matches;

    assert!(live_skill_reply_matches(7, 7, "install", "install"));
    assert!(!live_skill_reply_matches(7, 6, "install", "install"));
    assert!(!live_skill_reply_matches(7, 7, "install", "foreign"));
}

#[test]
fn live_installation_spends_only_unpinned_upgrade_preparation() {
    use cma_sandbox_ops::agent_worker::skill_publication_rules::{
        live_skill_preparation_retry, LiveSkillRetry,
    };
    let max = layer3_adapter::MAX_AGENT_SKILL_UPGRADE_PREPARATION_ATTEMPTS;
    assert_eq!(live_skill_preparation_retry(None, max), LiveSkillRetry::Retry);
    assert_eq!(live_skill_preparation_retry(Some((false, false, u32::MAX)), max), LiveSkillRetry::Retry);
    assert_eq!(live_skill_preparation_retry(Some((true, true, u32::MAX)), max), LiveSkillRetry::Retry);
    assert_eq!(live_skill_preparation_retry(Some((true, false, max - 2)), max), LiveSkillRetry::CountPreparation(max - 1));
    assert_eq!(live_skill_preparation_retry(Some((true, false, max - 1)), max), LiveSkillRetry::PreparationExhausted);
}

#[test]
fn live_install_mutation_refuses_either_counter_overflow() {
    use cma_sandbox_ops::agent_worker::skill_publication_rules::live_skill_mutation_counters;

    assert_eq!(live_skill_mutation_counters(2, 18, 0), Some((3, 18)));
    assert_eq!(
        live_skill_mutation_counters(u64::MAX - 1, u64::MAX - 2, 2),
        Some((u64::MAX, u64::MAX)),
    );
    assert_eq!(live_skill_mutation_counters(u64::MAX, 18, 0), None);
    assert_eq!(live_skill_mutation_counters(2, u64::MAX - 1, 2), None);
}

fn live_skill_runtime_request(upgrade: bool) -> layer3_adapter::wire::v4::InstallSkillRequest {
    use layer3_adapter::{
        wire::v4::{
            InstallSkillPayload, InstallSkillRequest, MutationProvenance, RuntimeIdentity,
        },
        AgentSkill, AgentSkillInstallRequest, AgentSlot,
    };

    let slot = AgentSlot::new("agent");
    let skill = AgentSkill {
        id: "skill".into(),
        name: None,
        version: Some("2".into()),
        archive_sha256: "b".repeat(64),
        source_url: "https://example.invalid/skill.tar".into(),
    };
    let install = if upgrade {
        let previous = AgentSkill {
            version: Some("1".into()),
            archive_sha256: "a".repeat(64),
            ..skill.clone()
        };
        AgentSkillInstallRequest::upgrade(slot, skill, previous, None, 1)
    } else {
        AgentSkillInstallRequest::new(slot, skill)
    };
    InstallSkillRequest::new_v4(
        7,
        InstallSkillPayload {
            rt_op_id: "install".into(),
            install,
        },
        MutationProvenance {
            originating_fence: 5,
            runtime: RuntimeIdentity {
                sandbox_id: "sandbox".into(),
                generation: 3,
                home_identity: "home".into(),
                boot_id: "boot".into(),
            },
            workspace_id: Some("workspace".into()),
        },
    )
}

#[test]
fn live_skill_routes_every_adapter_reply() {
    use cma_sandbox_ops::agent_worker::live_skill_reply::{observe_live_skill_reply, LiveSkillOutcome};
    use layer3_adapter::AdapterError;

    for upgrade in [false, true] {
        let request = live_skill_runtime_request(upgrade);
        let errors = super::receiver_incarnation::all_adapter_errors();
        let expected: [LiveSkillOutcome; 28] = [
            LiveSkillOutcome::Retry,
            LiveSkillOutcome::Failed(if upgrade { "runtime_skill_upgrade_rejected" } else { "runtime_skill_install_rejected" }.into()),
            LiveSkillOutcome::Retry,
            LiveSkillOutcome::Retry,
            LiveSkillOutcome::Retry,
            LiveSkillOutcome::Retry,
            LiveSkillOutcome::Retry,
            LiveSkillOutcome::Retry,
            LiveSkillOutcome::Retry,
            LiveSkillOutcome::Retry,
            LiveSkillOutcome::Retry,
            LiveSkillOutcome::Retry,
            LiveSkillOutcome::Retry,
            LiveSkillOutcome::Retry,
            LiveSkillOutcome::Retry,
            LiveSkillOutcome::Retry,
            LiveSkillOutcome::Retry,
            LiveSkillOutcome::Conflict,
            LiveSkillOutcome::Conflict,
            LiveSkillOutcome::Failed("agent_skill_upgrade_modified: Save edits outside the skill directory and restore the installed archive's files before retrying.".into()),
            if upgrade { LiveSkillOutcome::Failed("runtime_skill_upgrade_conflict".into()) } else { LiveSkillOutcome::Retry },
            LiveSkillOutcome::RuntimeHold(errors[21].clone()),
            LiveSkillOutcome::RuntimeHold(errors[22].clone()),
            LiveSkillOutcome::Retry,
            LiveSkillOutcome::Retry,
            LiveSkillOutcome::Failed(if upgrade { "runtime_skill_version_upgrade_unsupported" } else { "runtime_skill_install_unsupported" }.into()),
            LiveSkillOutcome::Retry,
            LiveSkillOutcome::Retry,
        ];
        for (error, expected) in errors.into_iter().zip(expected) {
            let observed = observe_live_skill_reply(Err(error.clone()), &request);
            assert_eq!(observed, expected, "{error:?}, upgrade={upgrade}");
        }
        assert_eq!(
            observe_live_skill_reply(Err(AdapterError::StaleFence { current_fence: 8 }), &request),
            LiveSkillOutcome::Conflict,
        );
    }
}

#[test]
fn live_skill_reply_requires_the_original_receipt_and_fence() {
    use cma_sandbox_ops::agent_worker::live_skill_reply::{observe_live_skill_reply, LiveSkillOutcome};
    use layer3_adapter::{
        wire::v4::{InstallSkillReceipt, InstallSkillResponse},
        AgentSkillInstallReceipt, AgentSlot,
    };

    let request = live_skill_runtime_request(true);
    let receipt = InstallSkillResponse {
        authority_fence: 7,
        receipt: InstallSkillReceipt {
            rt_op_id: request.request.rt_op_id.clone(),
            installed: AgentSkillInstallReceipt::from_request(&request.request.install),
        },
        runtime_status: None,
    };
    assert_eq!(observe_live_skill_reply(Ok(receipt.clone()), &request), LiveSkillOutcome::Installed);
    let changed: [fn(&mut InstallSkillResponse); 7] = [
        |reply| reply.authority_fence = 6,
        |reply| reply.receipt.rt_op_id = "foreign".into(),
        |reply| reply.receipt.installed.operation_id = "foreign".into(),
        |reply| reply.receipt.installed.request_sha256 = "c".repeat(64),
        |reply| reply.receipt.installed.agent_id = AgentSlot::new("foreign"),
        |reply| reply.receipt.installed.skill_id = "foreign".into(),
        |reply| reply.receipt.installed.archive_sha256 = "c".repeat(64),
    ];
    for change in changed {
        let mut wrong = receipt.clone();
        change(&mut wrong);
        assert_eq!(observe_live_skill_reply(Ok(wrong), &request), LiveSkillOutcome::Conflict);
    }
}

#[test]
fn live_skill_terminal_keeps_error_and_write_identity() {
    use cma_sandbox_ops::agent_worker::live_skill_mutation::prepare_live_skill_result;
    use layer2_core::sandbox::{
        store::SandboxStoreError, AgentLogKind, AgentSkillInstallStatus,
    };

    let mut agent = pending_agent();
    agent.revision = 13;
    agent.conversation.last_seq = 21;
    agent.work.attempts = 3;
    agent.work.cleanup_not_before = Some("2026-09-05T00:00:40Z".into());
    let now = lease_deadline() - Duration::from_secs(1);
    let expected_at = "2026-09-05T00:00:29Z";
    let cases = [
        (None, AgentSkillInstallStatus::Installed),
        (Some(""), AgentSkillInstallStatus::Failed),
        (Some("retained error"), AgentSkillInstallStatus::Failed),
    ];
    for (error, status) in cases {
        let mutation = prepare_live_skill_result(&agent, "worker", error, now).unwrap();
        let skill = mutation.agent.work.live_skills.last().unwrap();
        assert_eq!(skill.status, status);
        assert_eq!(skill.error.as_deref(), error);
        assert_eq!(mutation.expected_agent_revision, 13);
        assert_eq!(mutation.agent.revision, 14);
        assert_eq!(mutation.agent.conversation.last_seq, 22);
        assert_eq!(mutation.holder, "worker");
        assert_eq!(mutation.fence, 7);
        assert_eq!(mutation.agent.updated_at, expected_at);
        assert_eq!(mutation.appended_at, expected_at);
        assert_eq!(mutation.agent.work.ready_at, expected_at);
        assert_eq!(mutation.agent.work.attempts, 0);
        assert!(mutation.agent.work.lease.is_none());
        assert!(mutation.agent.work.cleanup_not_before.is_none());
        assert!(mutation.worktree.is_none() && mutation.sandbox_event.is_none());
        assert!(matches!(
            mutation.agent_logs.as_slice(),
            [AgentLogKind::SkillInstallationChanged { skill_id, status: recorded }]
                if skill_id.as_str() == "skill-original" && *recorded == status
        ));
    }
    assert!(matches!(
        prepare_live_skill_result(&agent, "other", None, now),
        Err(SandboxStoreError::Conflict)
    ));
    agent.conversation.last_seq = u64::MAX;
    assert!(matches!(
        prepare_live_skill_result(&agent, "worker", None, now),
        Err(SandboxStoreError::Conflict)
    ));
}

#[test]
fn live_skill_retry_applies_the_proved_counter_and_original_fence() {
    use cma_sandbox_ops::agent_worker::live_skill_mutation::prepare_live_skill_retry;
    use layer2_core::sandbox::store::SandboxStoreError;

    let mut agent = pending_agent();
    agent.revision = 11;
    agent.conversation.last_seq = 13;
    let skill = agent.work.live_skills.last_mut().unwrap();
    skill.previous = skill.material.take();
    skill.preparation_retries = 3;
    let now = lease_deadline() - Duration::from_secs(2);
    let ready_at = now + Duration::from_secs(10);
    let retry = prepare_live_skill_retry(&agent, "worker", now, ready_at, Some(4)).unwrap();
    assert_eq!(retry.fence, 7);
    assert_eq!(retry.expected_agent_revision, 11);
    assert_eq!(retry.agent.revision, 12);
    assert_eq!(retry.agent.conversation.last_seq, 13);
    assert_eq!(retry.agent.work.ready_at, "2026-09-05T00:00:38Z");
    assert_eq!(retry.agent.work.live_skills.last().unwrap().preparation_retries, 4);
    assert!(retry.agent.work.lease.is_none());
    assert!(retry.agent_logs.is_empty());

    let hold = prepare_live_skill_retry(&agent, "worker", now, ready_at, None).unwrap();
    assert_eq!(hold.agent.work.live_skills.last().unwrap().preparation_retries, 3);
    assert!(matches!(
        prepare_live_skill_retry(&agent, "other", now, ready_at, Some(4)),
        Err(SandboxStoreError::Conflict)
    ));
}
