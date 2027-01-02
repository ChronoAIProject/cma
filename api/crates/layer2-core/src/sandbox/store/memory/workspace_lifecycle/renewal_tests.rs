use super::*;
use crate::profiles::WorkspaceProfileRef;
use crate::sandbox::lifecycle::OpExecPhase;
use crate::sandbox::lifecycle_test_support::{sandbox, NOW};
use crate::sandbox::store::workspace_worker::tests::{bind_home, workspace};
use crate::sandbox::SandboxModelError;
use crate::WorkspaceProfileId;

#[test]
fn memory_terminal_frame_appends_before_installing_the_row() {
    let parent = crate::sandbox::tests::sandbox();
    let mut workspace = crate::sandbox::tests::workspace();
    workspace.status = WorkspaceStatus::Removing;
    workspace.work.attempts = 3;
    let mut state = State::default();
    state
        .workspaces
        .insert(workspace.id.clone(), workspace.clone());
    let at = "2026-12-01T00:00:00Z";
    let event = SandboxEventKind::WorkspaceRemoved {
        workspace_id: workspace.id.clone(),
    };

    assert_eq!(
        finish_memory_effect(
            &mut state,
            workspace.clone(),
            WorkspaceStatus::Removed,
            None,
            at,
            event.clone()
        ),
        Err(SandboxStoreError::NotFound),
    );
    assert_eq!(state.workspaces[&workspace.id], workspace);
    assert!(!state.sandbox_events.contains_key(&parent.id));

    let mut exhausted = workspace.clone();
    exhausted.revision = u64::MAX;
    let exhausted = finish_memory_effect(
        &mut state,
        exhausted,
        WorkspaceStatus::Removed,
        None,
        at,
        event.clone(),
    );
    assert_eq!(
        exhausted,
        Err(SandboxStoreError::Corrupt(
            SandboxModelError::invalid_value("workspace.revision").to_string()
        ))
    );
    assert_eq!(state.workspaces[&workspace.id], workspace);
    assert!(!state.sandbox_events.contains_key(&parent.id));

    let parent_id = parent.id.clone();
    state.sandboxes.insert(parent_id.clone(), parent);
    let existing = append_sandbox_event(
        &mut state,
        &parent_id,
        NOW.into(),
        SandboxEventKind::Created,
    )
    .unwrap();
    let removed = finish_memory_effect(
        &mut state,
        workspace.clone(),
        WorkspaceStatus::Removed,
        None,
        at,
        event.clone(),
    )
    .unwrap();
    assert_eq!(state.workspaces[&workspace.id], removed);
    assert_eq!(removed.revision, workspace.revision + 1);
    assert_eq!(removed.removed_at.as_deref(), Some(at));
    assert_eq!(removed.work.ready_at, at);
    assert_eq!(removed.work.attempts, 0);
    let events = &state.sandbox_events[&parent_id];
    assert_eq!(events.len(), 2);
    assert_eq!(events[0], existing);
    assert_eq!(events[1].sandbox_id, parent_id);
    assert_eq!(events[1].seq, 2);
    assert_eq!(events[1].appended_at, at);
    assert_eq!(events[1].kind, event);
}

#[tokio::test]
async fn workspace_removal_preempts_memory_create_once() {
    use std::time::{Duration, SystemTime};

    let store = InMemorySandboxStore::default();
    let mut parent = sandbox();
    bind_home(&mut parent);
    parent.revision = 1;
    let binding = parent.runtime.as_mut().unwrap();
    binding.boot_id = Some("a".repeat(32));
    binding.provision_generation = Some(1);
    store.create_sandbox(parent.clone()).await.unwrap();
    let proposed = workspace(
        &parent,
        WorkspaceProfileRef {
            id: WorkspaceProfileId("wkp_remove_preempt".into()),
            revision: 1,
        },
    );
    store.create_workspace(proposed.clone()).await.unwrap();
    let now = SystemTime::now();
    let at = crate::rfc3339_at(now);
    let held = store
        .claim_workspace_work(
            &proposed.id,
            "create-worker",
            at.clone(),
            crate::rfc3339_at(now + Duration::from_secs(15)),
        )
        .await
        .unwrap()
        .unwrap();
    let (create, _) = store.workspace_operation(&held).await.unwrap();
    let removal = store
        .begin_workspace_removal(&proposed.id, &proposed.owner, at.clone())
        .await
        .unwrap();
    let lease = store.lock().workspace_effects[&removal.id].lease.clone();
    assert_eq!(removal.status, WorkspaceStatus::Removing);
    assert_eq!(lease.op_kind, MajorOpKind::RemoveWorkspace);
    assert_eq!(lease.op_fence, create.op_fence + 1);
    assert_ne!(lease.op_id, create.op_id);
    assert_eq!(
        store
            .begin_workspace_removal(&proposed.id, &proposed.owner, at)
            .await
            .unwrap(),
        removal
    );
    assert_eq!(store.lock().workspace_effects[&removal.id].lease, lease);
    assert_eq!(
        store
            .pin_workspace_effect_target(&held, &create, &parent, &[])
            .await,
        Err(SandboxStoreError::Conflict)
    );
    assert!(store.lock().workspace_effects[&removal.id].target.is_none());
}

#[tokio::test]
async fn workspace_removal_first_memory_pin_requires_a_live_deadline() {
    use std::time::{Duration, SystemTime};

    let store = InMemorySandboxStore::default();
    let mut parent = sandbox();
    bind_home(&mut parent);
    parent.revision = 1;
    let binding = parent.runtime.as_mut().unwrap();
    binding.boot_id = Some("a".repeat(32));
    binding.provision_generation = Some(1);
    store.create_sandbox(parent.clone()).await.unwrap();
    let proposed = workspace(
        &parent,
        WorkspaceProfileRef {
            id: WorkspaceProfileId("wkp_remove_pin_deadline".into()),
            revision: 1,
        },
    );
    store.create_workspace(proposed.clone()).await.unwrap();
    let now = SystemTime::now();
    let at = crate::rfc3339_at(now);
    let removal = store
        .begin_workspace_removal(&proposed.id, &proposed.owner, at.clone())
        .await
        .unwrap();
    let events = store.sandbox_events(&parent.id, 0, 20).await.unwrap();
    let claim = store
        .claim_workspace_work(
            &removal.id,
            "remove-worker",
            at.clone(),
            crate::rfc3339_at(now + Duration::from_secs(15)),
        )
        .await
        .unwrap()
        .unwrap();
    let (live, _) = store.workspace_operation(&claim).await.unwrap();
    store
        .lock()
        .workspace_effects
        .get_mut(&removal.id)
        .unwrap()
        .lease
        .deadline_at_ms = workspace_clock_ms().unwrap();
    let (expired, _) = store.workspace_operation(&claim).await.unwrap();
    assert_eq!(
        store
            .pin_workspace_effect_target(&claim, &expired, &parent, &[])
            .await,
        Err(SandboxStoreError::Conflict)
    );
    assert!(store.lock().workspace_effects[&removal.id].target.is_none());
    store
        .lock()
        .workspace_effects
        .get_mut(&removal.id)
        .unwrap()
        .lease
        .deadline_at_ms = live.deadline_at_ms;
    let foreign = crate::sandbox::lifecycle_test_support::agent(
        "agt_unadmitted_removal_pin", "unadmitted-removal-pin", 0,
    );
    assert_eq!(
        store.pin_workspace_effect_target(&claim, &live, &parent, &[foreign]).await,
        Err(SandboxStoreError::Conflict)
    );
    assert!(store.lock().workspace_effects[&removal.id].target.is_none());
    store
        .pin_workspace_effect_target(&claim, &live, &parent, &[])
        .await
        .unwrap();
    let pinned = store.lock().workspace_effects[&removal.id].target.clone();
    assert!(pinned.is_some());

    let mut unadmitted = crate::sandbox::lifecycle_test_support::agent(
        "agt_unadmitted_removal_publication",
        "unadmitted-removal-publication",
        0,
    );
    unadmitted.workspace_id = claim.id.clone();
    unadmitted.sandbox_id = parent.id.clone();
    unadmitted.owner = parent.owner.clone();
    store
        .lock()
        .agents
        .insert(unadmitted.id.clone(), unadmitted.clone());
    assert_eq!(
        store
            .publish_workspace_removal(&claim, &parent, &live, &at)
            .await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        store.sandbox_events(&parent.id, 0, 20).await.unwrap(),
        events
    );
    store.lock().agents.remove(&unadmitted.id);

    let changes: [fn(&mut Sandbox); 4] = [
        |row| row.runtime.as_mut().unwrap().runtime_id = "other-runtime".into(),
        |row| {
            row.runtime.as_mut().unwrap().provision_generation = Some(2);
            row.lifecycle.runtime_generation_high_water = 2;
        },
        |row| row.runtime.as_mut().unwrap().boot_id = Some("b".repeat(32)),
        |row| row.lifecycle.home = None,
    ];
    for change in changes {
        let mut changed = parent.clone();
        change(&mut changed);
        assert_eq!(
            store
                .pin_workspace_effect_target(&claim, &live, &changed, &[])
                .await,
            Err(SandboxStoreError::Conflict)
        );
        assert!(store.lock().workspace_effects[&removal.id].target == pinned);
    }

    // An ambiguous Remove keeps the original runtime pin and effect key when
    // the expired worker is replaced.
    store
        .lock()
        .workspace_effects
        .get_mut(&removal.id)
        .unwrap()
        .lease
        .deadline_at_ms = workspace_clock_ms().unwrap();
    let (expired, _) = store.workspace_operation(&claim).await.unwrap();
    assert_eq!(
        store
            .publish_workspace_removal(&claim, &parent, &expired, &at)
            .await,
        Err(SandboxStoreError::Conflict)
    );
    store
        .fence_expired_workspace_effect(&claim, &expired)
        .await
        .unwrap();
    let (rollback, original_fence) = store.workspace_operation(&claim).await.unwrap();
    let takeover_at = operation_expiry(&rollback).unwrap();
    let successor = store
        .claim_workspace_work(
            &removal.id,
            "successor",
            takeover_at,
            crate::rfc3339_at(now + Duration::from_secs(15)),
        )
        .await
        .unwrap()
        .unwrap();
    let (successor_lease, successor_origin) = store.workspace_operation(&successor).await.unwrap();
    assert_eq!(successor_lease.phase, OpExecPhase::FencingRollback);
    assert_eq!(successor_lease.op_id, live.op_id);
    assert!(successor_lease.op_fence > live.op_fence);
    assert_eq!(successor_origin, original_fence);
    assert_eq!(
        successor_lease
            .effect_keys(removal.id.as_str())
            .supervisor_operation_key("remove-workspace"),
        live.effect_keys(removal.id.as_str())
            .supervisor_operation_key("remove-workspace")
    );
    assert_eq!(
        store
            .pin_workspace_effect_target(&claim, &rollback, &parent, &[])
            .await,
        Err(SandboxStoreError::Conflict)
    );
    store
        .pin_workspace_effect_target(&successor, &successor_lease, &parent, &[])
        .await
        .unwrap();
    assert!(store.lock().workspace_effects[&removal.id].target == pinned);

    let committed_at = crate::rfc3339_at(now + Duration::from_secs(5));
    assert_eq!(
        store
            .publish_workspace_removal(&claim, &parent, &rollback, &committed_at)
            .await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        store.sandbox_events(&parent.id, 0, 20).await.unwrap(),
        events
    );
    let mut wrong_runtime = parent.clone();
    wrong_runtime.runtime.as_mut().unwrap().boot_id = Some("e".repeat(32));
    assert_eq!(
        store.publish_workspace_removal(&successor, &wrong_runtime, &successor_lease, &committed_at).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(store.get_workspace(&successor.id).await.unwrap(), Some(successor.clone()));
    assert_eq!(store.sandbox_events(&parent.id, 0, 20).await.unwrap(), events);
    let removed = store
        .publish_workspace_removal(&successor, &parent, &successor_lease, &committed_at)
        .await
        .unwrap();
    assert_eq!(removed.status, WorkspaceStatus::Removed);
    assert_eq!(removed.revision, successor.revision + 1);
    assert_eq!(removed.removed_at.as_deref(), Some(committed_at.as_str()));
    assert!(removed.work.lease.is_none());
    assert_eq!(removed.work.ready_at, committed_at);
    assert_eq!(removed.work.attempts, 0);
    assert!(removed.operation_lease().is_none());
    {
        let state = store.lock();
        let retained = &state.workspace_effects[&removed.id];
        assert_eq!(retained.lease, successor_lease);
        assert!(retained.target == pinned);
    }
    assert_eq!(
        store
            .publish_workspace_removal(&successor, &parent, &successor_lease, &committed_at)
            .await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        store.get_workspace(&removed.id).await.unwrap(),
        Some(removed)
    );
    let published = store.sandbox_events(&parent.id, 0, 20).await.unwrap();
    assert!(published.starts_with(&events));
    let [receipt] = &published[events.len()..] else {
        panic!("expected a single Workspace removal event");
    };
    assert_eq!(
        receipt.kind,
        SandboxEventKind::WorkspaceRemoved {
            workspace_id: removal.id
        }
    );
}

#[tokio::test]
async fn workspace_is_discoverable_at_canonical_expiry_without_a_heartbeat() {
    let store = InMemorySandboxStore::default();
    let mut parent = sandbox();
    parent.revision = 1;
    store.create_sandbox(parent.clone()).await.unwrap();
    let proposed = workspace(
        &parent,
        WorkspaceProfileRef {
            id: WorkspaceProfileId("wkp_initial_claim".into()),
            revision: 1,
        },
    );
    store.create_workspace(proposed.clone()).await.unwrap();

    let shard = crate::sandbox_shard_id(parent.id.as_str());
    let original = WorkScope {
        member_instance_id: "departed",
        protocol: PROTOCOL_VERSION,
        buckets: &[shard],
        placement_revision: 1,
    };
    let successor = WorkScope {
        member_instance_id: "successor",
        ..original
    };
    let at = |offset| {
        crate::rfc3339_at(
            std::time::SystemTime::UNIX_EPOCH
                + std::time::Duration::from_secs(
                    crate::seconds_from_rfc3339(NOW).unwrap() + offset,
                ),
        )
    };
    let due = store
        .due_workspace_work_in(&original, NOW, None, 10)
        .await
        .unwrap();
    let claimed = store
        .claim_workspace_work_in(&original, &due.candidates[0], at(0), at(15))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claimed.work.lease.as_ref().unwrap().expires_at, at(5));
    assert_eq!(
        store.get_workspace(&proposed.id).await.unwrap(),
        Some(claimed)
    );
    assert!(store
        .due_workspace_work_in(&successor, &at(4), None, 10)
        .await
        .unwrap()
        .candidates
        .is_empty());

    let due = store
        .due_workspace_work_in(&successor, &at(5), None, 10)
        .await
        .unwrap();
    let taken_over = store
        .claim_workspace_work_in(&successor, &due.candidates[0], at(5), at(20))
        .await
        .unwrap()
        .unwrap();
    let lease = taken_over.work.lease.as_ref().unwrap();
    assert_eq!(lease.holder, "successor");
    assert_eq!(lease.expires_at, at(10));
    assert_eq!(
        store.get_workspace(&proposed.id).await.unwrap(),
        Some(taken_over)
    );
}

#[tokio::test]
async fn workspace_renewal_expires_with_the_operation_and_fences_successors() {
    let store = InMemorySandboxStore::default();
    let mut parent = sandbox();
    parent.revision = 1;
    store.create_sandbox(parent.clone()).await.unwrap();
    let proposed = workspace(
        &parent,
        WorkspaceProfileRef {
            id: WorkspaceProfileId("wkp_renewal".into()),
            revision: 1,
        },
    );
    store.create_workspace(proposed.clone()).await.unwrap();
    let at = |offset| {
        crate::rfc3339_at(
            std::time::SystemTime::UNIX_EPOCH
                + std::time::Duration::from_secs(
                    crate::seconds_from_rfc3339(NOW).unwrap() + offset,
                ),
        )
    };
    let claim = |holder: &'static str, offset| {
        let store = &store;
        let id = &proposed.id;
        async move {
            store
                .claim_workspace_work(id, holder, at(offset), at(offset + 15))
                .await
        }
    };
    let first = claim("original", 0).await.unwrap().unwrap();
    let renew = async |claimed: &Workspace, offset| {
        store
            .renew_workspace_authority(claimed, &at(offset), &at(offset + 15))
            .await
    };
    let grant = renew(&first, 3).await.unwrap().unwrap();
    assert_eq!(grant.expires_at, at(8));
    assert_eq!(grant.valid_for, ActiveOpLease::LEASE_DURATION);
    let before = store.get_workspace(&first.id).await.unwrap().unwrap();
    assert_eq!(before.work.lease.as_ref().unwrap().expires_at, at(8));
    let first_fence = store.lock().workspace_effects[&first.id].lease.op_fence;
    assert_eq!(renew(&first, 8).await.unwrap(), None);
    assert_eq!(store.get_workspace(&first.id).await.unwrap(), Some(before));

    let reacquired = claim("original", 8).await.unwrap().unwrap();
    let second_fence = store.lock().workspace_effects[&first.id].lease.op_fence;
    assert!(second_fence > first_fence);
    assert_eq!(renew(&first, 9).await.unwrap(), None);
    assert_eq!(
        renew(&reacquired, 9).await.unwrap().unwrap().expires_at,
        at(14)
    );

    let successor = claim("successor", 14).await.unwrap().unwrap();
    let lease = store.lock().workspace_effects[&first.id].lease.clone();
    assert!(lease.op_fence > second_fence);
    assert_eq!(lease.originating_fence(), first_fence);
    assert_eq!(renew(&reacquired, 15).await.unwrap(), None);
    assert_eq!(
        store.get_workspace(&first.id).await.unwrap(),
        Some(successor.clone())
    );
    let original = store.lock().workspace_effects.remove(&first.id).unwrap();
    assert_eq!(renew(&successor, 16).await.unwrap(), None);
    assert_eq!(
        store.get_workspace(&first.id).await.unwrap(),
        Some(successor.clone())
    );
    store.lock().workspace_effects.insert(first.id, original);
    assert_eq!(
        renew(&successor, 16).await.unwrap().unwrap().expires_at,
        at(21)
    );
}

#[tokio::test]
async fn prepare_recovery_refuses_an_older_discard_at_the_same_timestamp() {
    use crate::{Authorization, Caller, Capability};
    use std::time::{Duration, SystemTime};

    let store = InMemorySandboxStore::default();
    let mut parent = sandbox();
    bind_home(&mut parent);
    parent.revision = 1;
    let binding = parent.runtime.as_mut().unwrap();
    binding.boot_id = Some("a".repeat(32));
    binding.provision_generation = Some(1);
    store.create_sandbox(parent.clone()).await.unwrap();

    let mut original = workspace(
        &parent,
        WorkspaceProfileRef {
            id: WorkspaceProfileId("wkp_same_timestamp".into()),
            revision: 1,
        },
    );
    original.origin = WorkspaceOrigin::Manual;
    original.profile.digest = crate::profiles::content_digest(&original.profile.content).unwrap();
    original.work.execution = Some(Default::default());
    store.create_workspace(original.clone()).await.unwrap();
    let now = SystemTime::now();
    let at = crate::rfc3339_at(now);
    let claimed = store
        .claim_workspace_work(
            &original.id,
            "member",
            at.clone(),
            crate::rfc3339_at(now + Duration::from_secs(10)),
        )
        .await
        .unwrap()
        .unwrap();
    let (old_lease, _) = store.workspace_operation(&claimed).await.unwrap();
    store
        .pin_workspace_effect_target(&claimed, &old_lease, &parent, &[])
        .await
        .unwrap();
    let events = store.sandbox_events(&parent.id, 0, 10).await.unwrap();
    let discarded = store
        .publish_workspace_initialization_discard(&claimed, &parent, &old_lease, &at)
        .await
        .unwrap();

    let failure = TypedFailure {
        class: Workspace::INITIALIZATION_DISCARDED_CLASS.into(),
        detail: "runtime confirmed Workspace initialization was discarded".into(),
    };
    assert_eq!(discarded.status, WorkspaceStatus::Failed);
    assert_eq!(discarded.failed, Some(failure.clone()));
    assert_eq!(
        store.lock().workspace_effects[&original.id].discarded_initialization,
        Some((old_lease.op_id.clone(), old_lease.op_fence))
    );
    let published = store.sandbox_events(&parent.id, 0, 10).await.unwrap();
    assert_eq!(&published[..events.len()], events.as_slice());
    assert_eq!(published.len(), events.len() + 1);
    assert_eq!(
        published.last().unwrap().kind,
        SandboxEventKind::WorkspaceFailed {
            workspace_id: claimed.id.clone(),
            failure,
        }
    );

    let caller = Caller::new(
        parent.owner.clone(),
        Authorization::new([Capability::UseOwnSandboxes]),
    );
    let second = store
        .begin_workspace_prepare_recovery(&original.id, &caller, "second", at.clone())
        .await
        .unwrap();
    let new_lease = store.lock().workspace_effects[&original.id].lease.clone();
    assert_ne!(new_lease.op_id, old_lease.op_id);
    assert_eq!(new_lease.op_fence, old_lease.op_fence + 1);

    let mut unconfirmed = second.clone();
    unconfirmed.work.reset_schedule(at.clone());
    unconfirmed.settle_prepare_recovery(&new_lease.op_id, discarded.failed.as_ref());
    unconfirmed
        .transition(WorkspaceStatus::Failed, at.clone(), discarded.failed)
        .unwrap();
    assert_eq!(unconfirmed.work.ready_at, discarded.work.ready_at);
    store
        .save_workspace(second.revision, unconfirmed.clone())
        .await
        .unwrap();

    for stale in [
        None,
        Some((old_lease.op_id.clone(), old_lease.op_fence)),
        Some((old_lease.op_id.clone(), new_lease.op_fence)),
        Some((new_lease.op_id.clone(), old_lease.op_fence)),
    ] {
        store
            .lock()
            .workspace_effects
            .get_mut(&original.id)
            .unwrap()
            .discarded_initialization = stale;
        assert_eq!(
            store
                .begin_workspace_prepare_recovery(&original.id, &caller, "third", at.clone())
                .await,
            Err(SandboxStoreError::WorkspaceRecoveryConflict),
        );
        assert_eq!(
            store.get_workspace(&original.id).await.unwrap(),
            Some(unconfirmed.clone())
        );
        assert_eq!(
            store.lock().workspace_effects[&original.id].lease,
            new_lease
        );
    }
}
