use super::seed_historical_capture;
use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use crate::sandbox::lifecycle_test_support::{agent, checkpoint, sandbox, NOW};
use crate::sandbox::lifecycle_tests::lease;
use crate::sandbox::store::{
    checkpoint_capture::{
        profile_agents_pending, validate_checkpoint_capture_quiet, validate_checkpoint_capture_work,
    },
    AgentLogStore, AgentStore, AgentWorkerStore, SandboxCheckpointAgentGuard,
    SandboxCheckpointMutation, SandboxLifecycleAgentScope, SandboxLifecycleExecutionStore,
    SandboxLifecycleMutation, SandboxMutationGuard, SandboxStore, SandboxStoreError,
    SandboxTransaction, SandboxTransactionStore, SandboxWorkerStore, WorkspaceStore,
};
use crate::sandbox::*;

pub(super) const LATER: &str = "2026-09-05T00:31:00Z";
pub(super) const EXPIRES: &str = "2026-09-05T00:36:00Z";
pub(super) const HOLDER: &str = "checkpoint-worker";

#[test]
fn historical_checkpoint_and_credential_work_survive_until_exact_writer_resume() {
    let mut value = active();
    value.work = SandboxWorkState::settled(EXPIRES.into());
    let work = value.work.clone();
    value.lifecycle.checkpoints.latest = Some(checkpoint(1, NOW));
    seed_historical_capture(&mut value, NOW);
    let authority = value
        .lifecycle
        .checkpoint_capture
        .as_ref()
        .unwrap()
        .authority
        .clone();
    claim(&mut value);
    let claimed = value.clone();
    assert!(value
        .complete_checkpoint_writer_resume(HOLDER, fence(&value), LATER.into())
        .is_err());
    assert_eq!(value, claimed);
    value
        .require_checkpoint_writer_resume(HOLDER, fence(&value), LATER.into())
        .unwrap();
    assert_eq!(value.work, work);
    assert_eq!(
        value.lifecycle.checkpoint_capture.as_ref().unwrap().phase,
        SandboxCheckpointCapturePhase::ResumeWriters
    );
    assert_eq!(
        value
            .lifecycle
            .checkpoint_capture
            .as_ref()
            .unwrap()
            .authority,
        authority
    );
    assert_eq!(
        value.lifecycle.checkpoints.latest.as_ref().unwrap().epoch,
        1
    );
    let mut restored: Sandbox =
        serde_json::from_value(serde_json::to_value(&value).unwrap()).unwrap();
    claim(&mut restored);
    let original = restored.clone();
    assert!(restored
        .complete_checkpoint_writer_resume(HOLDER, fence(&restored) + 1, LATER.into())
        .is_err());
    assert_eq!(restored, original);
    restored
        .complete_checkpoint_writer_resume(HOLDER, fence(&restored), LATER.into())
        .unwrap();
    assert!(restored.lifecycle.checkpoint_capture.is_none());
    assert_eq!(restored.work, work);
}

#[test]
fn retirement_preserves_independently_acquired_checkpoint_debt() {
    let mut periodic = active();
    seed_historical_capture(&mut periodic, NOW);
    let before = periodic.clone();
    let retirement = lease(
        periodic.operation_lease(),
        "retire",
        MajorOpKind::RetireSandbox,
        LATER,
    );
    periodic
        .begin_retirement(LATER.into(), retirement.clone())
        .unwrap();
    periodic.validate().unwrap();
    assert_eq!(periodic.in_flight_operation(), Some(&retirement));
    assert_eq!(
        periodic.lifecycle.checkpoint_capture,
        before.lifecycle.checkpoint_capture
    );
    before
        .validate_checkpoint_capture_successor(&periodic)
        .unwrap();
    let mut erased = periodic.clone();
    erased.lifecycle.checkpoint_capture = None;
    assert!(periodic
        .validate_checkpoint_capture_successor(&erased)
        .is_err());

    let mut pausing = crate::sandbox::runtime_update_test_support::native();
    let pause = lease(
        pausing.operation_lease(),
        "pause",
        MajorOpKind::PauseSandbox,
        NOW,
    );
    pausing
        .begin_pause(NOW.into(), None, pause.clone())
        .unwrap();
    let retire = lease(Some(&pause), "retire", MajorOpKind::RetireSandbox, LATER);
    pausing
        .begin_retirement(LATER.into(), retire.clone())
        .unwrap();
    assert_eq!(pausing.in_flight_operation(), Some(&retire));
    assert!(pausing.lifecycle.checkpoint_capture.is_none());
    pausing.validate().unwrap();
}

#[test]
fn only_exact_runtime_loss_discards_capture_debt_without_resume() {
    let mut value = active();
    let archived = checkpoint(1, NOW);
    value.lifecycle.checkpoints.latest = Some(archived.clone());
    seed_historical_capture(&mut value, LATER);
    value
        .recover_runtime_loss(&[], false, LATER.into())
        .unwrap();
    assert_eq!(value.status, SandboxStatus::Failed);
    assert!(value.in_flight_operation().is_none());
    assert!(value.lifecycle.checkpoint_capture.is_none());
    assert_eq!(value.lifecycle.checkpoints.latest, Some(archived));
    assert!(value.runtime.is_none());
    value.validate().unwrap();
}

#[tokio::test]
async fn existing_debt_resumes_atomically_and_generic_writes_cannot_erase_it() {
    let store = InMemorySandboxStore::default();
    let mut current = active();
    seed_historical_capture(&mut current, LATER);
    current.revision = 1;
    store.create_sandbox(current.clone()).await.unwrap();
    let mut erased = current.clone();
    erased.lifecycle.checkpoint_capture = None;
    erased.revision += 1;
    assert_eq!(
        store.save_sandbox(current.revision, erased.clone()).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        store
            .commit(SandboxTransaction::SaveSandboxAndAppend {
                command_revival: None,
                released_runtime: None,
                expected_revision: current.revision,
                sandbox: Box::new(erased),
                event_at: LATER.into(),
                event: SandboxEventKind::Created,
            })
            .await,
        Err(SandboxStoreError::Conflict)
    );
    assert!(store
        .claim_sandbox_work(&current.id, HOLDER, LATER.into(), EXPIRES.into())
        .await
        .unwrap()
        .is_none());
    let mut claimed = current.clone();
    claim(&mut claimed);
    store
        .commit_sandbox_lifecycle(mutation(&current, claimed.clone()))
        .await
        .unwrap();
    let mut resumed = claimed.clone();
    resumed
        .require_checkpoint_writer_resume(HOLDER, fence(&claimed), LATER.into())
        .unwrap();
    let mut writer = agent("agt_a", "conversation-a", 0);
    writer.revision = 1;
    let checkpoint = checkpoint(1, LATER);
    let mut forged = resumed.clone();
    forged
        .lifecycle
        .checkpoints
        .publish(checkpoint.clone())
        .unwrap();
    let mut publication = SandboxCheckpointMutation {
        guard: SandboxMutationGuard::capture(&claimed),
        agents: Vec::new(),
        nonblocking: false,
        checkpoint,
        sandbox: forged,
        appended_at: LATER.into(),
    };
    for expected_writer in [None, Some(writer.clone())] {
        if let Some(writer) = &expected_writer {
            store.create_agent(writer.clone()).await.unwrap();
            publication
                .agents
                .push(SandboxCheckpointAgentGuard::capture(writer));
        }
        assert_eq!(
            store.publish_sandbox_checkpoint(publication.clone()).await,
            Err(SandboxStoreError::Conflict)
        );
        assert_eq!(
            store.get_sandbox(&claimed.id).await.unwrap(),
            Some(claimed.clone())
        );
        assert_eq!(store.get_agent(&writer.id).await.unwrap(), expected_writer);
    }

    let resume = mutation(&claimed, resumed.clone());
    store
        .commit_sandbox_lifecycle(resume.clone())
        .await
        .unwrap();
    assert_eq!(
        store.commit_sandbox_lifecycle(resume).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        store.get_sandbox(&current.id).await.unwrap(),
        Some(resumed.clone())
    );
    let mut settling = resumed.clone();
    claim(&mut settling);
    store
        .commit_sandbox_lifecycle(mutation(&resumed, settling.clone()))
        .await
        .unwrap();
    let mut settled = settling.clone();
    settled
        .complete_checkpoint_writer_resume(HOLDER, fence(&settling), LATER.into())
        .unwrap();
    store
        .commit_sandbox_lifecycle(mutation(&settling, settled.clone()))
        .await
        .unwrap();
    assert!(settled.lifecycle.checkpoint_capture.is_none());
    assert_eq!(store.get_sandbox(&current.id).await.unwrap(), Some(settled));
}

#[tokio::test]
async fn online_capture_refuses_missing_log_evidence_and_leaves_no_debt() {
    let store = InMemorySandboxStore::default();
    let mut current = active();
    current.revision = 1;
    store.create_sandbox(current.clone()).await.unwrap();
    let mut writer = agent("agt_bad_tail", "capture-conversation", 1);
    writer.revision = 1;
    let activity = SandboxAgentActivity::from_live_agent(&writer, None).unwrap();
    assert!(activity.newest_log.is_none());
    assert_eq!(
        validate_checkpoint_capture_quiet(&current, &[activity], LATER),
        Err(SandboxStoreError::Conflict)
    );
    store.create_agent(writer).await.unwrap();
    let mut next = current.clone();
    seed_historical_capture(&mut next, LATER);
    assert_eq!(
        store
            .commit_sandbox_lifecycle(mutation(&current, next))
            .await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(store.get_sandbox(&current.id).await.unwrap(), Some(current));
}

#[tokio::test]
async fn historical_capture_debt_blocks_an_otherwise_claimable_child() {
    let mut current = active();
    current.revision = 1;
    let mut writer = agent("agt_capture", "capture-conversation", 0);
    writer.revision = 1;
    writer.hydrate_operation_lease(ActiveOpLease::successor(
        None,
        "capture-startup".into(),
        MajorOpKind::StartAgent,
        HOLDER.into(),
        i64::try_from(crate::seconds_from_rfc3339(NOW).unwrap()).unwrap() * 1000,
    ));
    assert!(
        validate_checkpoint_capture_work(&current, std::slice::from_ref(&writer), &[]).is_err()
    );

    writer.status = AgentStatus::Stopping;
    writer.requested_stop_reason = Some(AgentStopReason::Owner);
    writer.work = AgentWorkState::settled(NOW.into());
    writer.hydrate_operation_lease(ActiveOpLease::successor(
        None,
        "capture-stop".into(),
        MajorOpKind::StopAgent,
        "unclaimed".into(),
        i64::try_from(crate::seconds_from_rfc3339(LATER).unwrap()).unwrap() * 1000,
    ));

    let control = InMemorySandboxStore::default();
    control.create_sandbox(current.clone()).await.unwrap();
    control.create_agent(writer.clone()).await.unwrap();
    let claimed = control
        .claim_agent_work(&writer.id, HOLDER, LATER.into(), EXPIRES.into())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claimed.operation_lease().unwrap().owner_member, HOLDER);

    let store = InMemorySandboxStore::default();
    seed_historical_capture(&mut current, LATER);
    current.revision = 1;
    store.create_sandbox(current.clone()).await.unwrap();
    store.create_agent(writer.clone()).await.unwrap();
    assert!(store
        .claim_agent_work(&writer.id, HOLDER, LATER.into(), EXPIRES.into())
        .await
        .unwrap()
        .is_none());
    assert_eq!(store.get_agent(&writer.id).await.unwrap(), Some(writer));
    assert_eq!(store.get_sandbox(&current.id).await.unwrap(), Some(current));
}

#[tokio::test]
async fn ready_workspace_keeps_its_pinned_profile_roster_and_refuses_online_capture() {
    let store = InMemorySandboxStore::default();
    let mut current = active();
    current.revision = 1;
    let mut child = agent("agt_profile_capture", "profile-conversation", 0);
    child.revision = 1;
    let workspace = profile_workspace(&current, &child);
    child.origin = AgentOrigin::WorkspaceProfile { index: 0 };
    child.creation_key = crate::sandbox::agent::profile_agent_creation_key(&workspace.id, 0);
    store.create_sandbox(current.clone()).await.unwrap();
    assert!(profile_agents_pending(&workspace, &[]));
    store.create_workspace(workspace.clone()).await.unwrap();
    let mut next = current.clone();
    seed_historical_capture(&mut next, LATER);
    assert_eq!(
        store
            .commit_sandbox_lifecycle(mutation(&current, next.clone()))
            .await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        store.get_sandbox(&current.id).await.unwrap(),
        Some(current.clone())
    );
    child.conversation.last_seq = 1;
    store.create_agent(child.clone()).await.unwrap();
    store
        .append_agent_log(
            &child.id,
            "2026-09-05T00:28:00Z".into(),
            AgentLogKind::Created {
                workspace_id: child.workspace_id.clone(),
                worktree_id: child.worktree_id.clone(),
            },
        )
        .await
        .unwrap();
    assert!(!profile_agents_pending(&workspace, &[child]));
    assert_eq!(
        store
            .commit_sandbox_lifecycle(mutation(&current, next))
            .await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(store.get_sandbox(&current.id).await.unwrap(), Some(current));
}

#[test]
fn profile_capture_readiness_accepts_trigger_reuse_but_not_unrelated_agents() {
    let current = active();
    let mut child = agent("agt_profile_capture", "profile-conversation", 0);
    let workspace = profile_workspace(&current, &child);
    let eligible = |child: &Agent, workspace: &Workspace| {
        validate_checkpoint_capture_work(
            &current,
            std::slice::from_ref(child),
            std::slice::from_ref(workspace),
        )
        .is_ok()
    };
    assert!(!eligible(&child, &workspace));
    child.origin = AgentOrigin::Trigger {
        trigger_id: "trg_profile".into(),
        launch_id: "lch_profile".into(),
    };
    assert!(!eligible(&child, &workspace));
    child.creation_key = "trigger-profile:launch:agent".into();
    assert!(eligible(&child, &workspace));
    child.profile.revision += 1;
    assert!(!eligible(&child, &workspace));
    child.profile.revision -= 1;
    child.workspace_id = crate::WorkspaceId("wks_other".into());
    assert!(!eligible(&child, &workspace));
    child.workspace_id = workspace.id.clone();
    let mut duplicate = workspace.clone();
    duplicate
        .profile
        .content
        .agent_profiles
        .push(duplicate.profile.content.agent_profiles[0].clone());
    assert!(!eligible(&child, &duplicate));
    for origin in [
        child.origin.clone(),
        AgentOrigin::WorkspaceProfile { index: 0 },
    ] {
        child.origin = origin;
        if matches!(child.origin, AgentOrigin::WorkspaceProfile { .. }) {
            child.creation_key =
                crate::sandbox::agent::profile_agent_creation_key(&workspace.id, 0);
        }
        for status in [AgentStatus::Stopped, AgentStatus::Deleted] {
            child.status = status;
            assert!(eligible(&child, &workspace));
        }
    }
}

fn profile_workspace(sandbox: &Sandbox, child: &Agent) -> Workspace {
    use crate::profiles::{
        AgentProfileRef, WorkspaceLocation, WorkspaceProfileContent, WorkspaceProfileSnapshot,
    };
    Workspace {
        id: child.workspace_id.clone(),
        sandbox_id: sandbox.id.clone(),
        owner: sandbox.owner.clone(),
        origin: WorkspaceOrigin::Manual,
        profile: WorkspaceProfileSnapshot {
            id: crate::WorkspaceProfileId("wkp_capture".into()),
            revision: 1,
            digest: "e".repeat(64),
            content: WorkspaceProfileContent {
                location: WorkspaceLocation::Directory {
                    name: "capture".into(),
                },
                name: "capture".into(),
                setup_commands: Vec::new(),
                agent_profiles: vec![AgentProfileRef {
                    id: child.profile.id.clone(),
                    revision: child.profile.revision,
                }],
            },
        },
        name: "capture".into(),
        path: "/home/cma/capture".into(),
        source: WorkspaceSource::Empty,
        resolved_commit: Some("f".repeat(40)),
        status: WorkspaceStatus::Ready,
        work: WorkspaceWorkState::new(NOW.into()),
        next_worktree_number: 1,
        created_at: NOW.into(),
        ready_at: Some(NOW.into()),
        failed: None,
        removed_at: None,
        revision: 1,
    }
}

pub(super) fn active() -> Sandbox {
    let mut value = sandbox();
    value.runtime.as_mut().unwrap().provision_generation = Some(1);
    value.lifecycle.runtime_generation_high_water = 1;
    value
}

pub(super) fn claim(value: &mut Sandbox) {
    value
        .claim_checkpoint_capture(HOLDER.into(), LATER.into(), EXPIRES.into())
        .unwrap();
}

pub(super) fn fence(value: &Sandbox) -> u64 {
    value
        .lifecycle
        .checkpoint_capture
        .as_ref()
        .unwrap()
        .work
        .lease
        .as_ref()
        .unwrap()
        .fence
}

pub(super) fn mutation(current: &Sandbox, sandbox: Sandbox) -> SandboxLifecycleMutation {
    SandboxLifecycleMutation {
        guard: SandboxMutationGuard::capture(current),
        sandbox,
        agents: Vec::new(),
        agent_scope: SandboxLifecycleAgentScope::Touched,
        appended_at: LATER.into(),
        events: Vec::new(),
    }
}
