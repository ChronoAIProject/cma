use super::*;
use crate::profiles::WorkspaceProfileRef;
use crate::sandbox::lifecycle_test_support::sandbox;
use crate::sandbox::store::workspace_worker::tests::{bind_home, workspace};
use crate::WorkspaceProfileId;
use std::time::{Duration, SystemTime};

struct ClaimFixture {
    store: InMemorySandboxStore,
    parent: Sandbox,
    proposed: Workspace,
    start: SystemTime,
}

impl ClaimFixture {
    async fn new(admitted: bool) -> Self {
        let store = InMemorySandboxStore::default();
        let mut parent = sandbox();
        parent.revision = 1;
        bind_home(&mut parent);
        let runtime = parent.runtime.as_mut().unwrap();
        runtime.boot_id = Some("a".repeat(32));
        runtime.provision_generation = Some(1);
        store.create_sandbox(parent.clone()).await.unwrap();
        let mut proposed = workspace(
            &parent,
            WorkspaceProfileRef {
                id: WorkspaceProfileId("wkp_claim_contract".into()),
                revision: 1,
            },
        );
        let start = SystemTime::now();
        let at = crate::rfc3339_at(start);
        proposed.origin = WorkspaceOrigin::Manual;
        proposed.profile.digest =
            crate::profiles::content_digest(&proposed.profile.content).unwrap();
        proposed.work.execution = Some(Default::default());
        proposed.work.ready_at = at.clone();
        if admitted {
            assert_eq!(
                store
                    .admit_workspace(WorkspaceAdmission {
                        workspace: proposed.clone(),
                        binding: None,
                        kind: WorkspaceAdmissionKind::Manual,
                        event_at: at,
                    })
                    .await
                    .unwrap(),
                WorkspaceAdmissionResult::Created(proposed.clone())
            );
            parent = store.get_sandbox(&parent.id).await.unwrap().unwrap();
        } else {
            store.create_workspace(proposed.clone()).await.unwrap();
        }
        Self {
            store,
            parent,
            proposed,
            start,
        }
    }

    fn at(&self, offset: u64) -> String {
        crate::rfc3339_at(self.start + Duration::from_secs(offset))
    }

    fn scope<'a>(&self, member: &'a str, buckets: &'a [u16]) -> WorkScope<'a> {
        WorkScope {
            member_instance_id: member,
            protocol: PROTOCOL_VERSION,
            buckets,
            placement_revision: 11,
        }
    }

    async fn claim(
        &self,
        member: &str,
        candidate: &ScopedCandidate<Workspace>,
        at: u64,
        until: u64,
    ) -> Result<Option<Workspace>, SandboxStoreError> {
        self.store
            .claim_workspace_work_in(
                &self.scope(member, &[candidate.shard_id]),
                candidate,
                self.at(at),
                self.at(until),
            )
            .await
    }

    async fn due(&self, at: u64) -> Vec<ScopedCandidate<Workspace>> {
        self.store
            .due_workspace_work_in(
                &self.scope(
                    "member-a",
                    &[crate::sandbox_shard_id(self.parent.id.as_str())],
                ),
                &self.at(at),
                None,
                10,
            )
            .await
            .unwrap()
            .candidates
    }

    async fn events(&self) -> Vec<SandboxEvent> {
        self.store
            .sandbox_events(&self.parent.id, 0, 10)
            .await
            .unwrap()
    }

    async fn row(&self) -> Workspace {
        self.store
            .get_workspace(&self.proposed.id)
            .await
            .unwrap()
            .unwrap()
    }

    fn operation(&self) -> ActiveOpLease {
        self.store.lock().workspace_effects[&self.proposed.id]
            .lease
            .clone()
    }
}

#[tokio::test]
async fn workspace_recovery_without_physical_stop_does_not_dispatch_to_a_successor() {
    use crate::sandbox::tests::UnusedRuntime;
    use cma_operation_runner::workspace::displacement::WorkspaceDisplacement;

    let f = ClaimFixture::new(true).await;
    let initial = f.due(0).await.remove(0);
    let claimed = f.claim("member-a", &initial, 0, 15).await.unwrap().unwrap();
    let (lease, _) = f.store.workspace_operation(&claimed).await.unwrap();
    let adapter = UnusedRuntime {
        status: None,
        file_root: None,
    };
    let now = f.at(0);
    let observe = || {
        f.store
            .reconcile_workspace_initialization(&claimed, &lease, &now, &adapter, "fixture")
    };
    assert_eq!(observe().await.unwrap(), WorkspaceDisplacement::Continue);
    let original_parent = f.store.lock().sandboxes.remove(&f.parent.id).unwrap();
    assert_eq!(observe().await.unwrap(), WorkspaceDisplacement::Continue);
    f.store
        .lock()
        .sandboxes
        .insert(f.parent.id.clone(), original_parent.clone());
    f.store
        .pin_workspace_initialization_target(&claimed, &lease, &f.parent, None)
        .await
        .unwrap();
    assert_eq!(observe().await.unwrap(), WorkspaceDisplacement::Continue);
    let events = f.events().await;
    let pin = f.store.lock().workspace_effects[&claimed.id].target.clone();
    f.store.lock().sandboxes.remove(&f.parent.id).unwrap();
    assert_eq!(observe().await, Err(SandboxStoreError::Conflict));
    let mut wrong_owner = original_parent.clone();
    wrong_owner.owner = crate::SubjectId::new("foreign-owner");
    wrong_owner.status = SandboxStatus::Retired;
    f.store
        .lock()
        .sandboxes
        .insert(f.parent.id.clone(), wrong_owner);
    assert_eq!(observe().await, Err(SandboxStoreError::Conflict));
    for status in [SandboxStatus::Retiring, SandboxStatus::Retired] {
        let mut retired = original_parent.clone();
        retired.status = status;
        f.store
            .lock()
            .sandboxes
            .insert(f.parent.id.clone(), retired);
        assert_eq!(observe().await.unwrap(), WorkspaceDisplacement::Continue);
    }
    let mut missing_target = original_parent.clone();
    missing_target.runtime = None;
    f.store
        .lock()
        .sandboxes
        .insert(f.parent.id.clone(), missing_target);
    assert_eq!(observe().await.unwrap(), WorkspaceDisplacement::WaitForStop);
    let mut corrupt = original_parent.clone();
    corrupt
        .lifecycle
        .home
        .as_mut()
        .unwrap()
        .receipt
        .as_mut()
        .unwrap()
        .request_sha256 = "foreign".into();
    let Err(error) = WorkspaceEffectTarget::from_parent(&claimed, &corrupt) else {
        panic!("the corrupt Home must fail validation");
    };
    f.store
        .lock()
        .sandboxes
        .insert(f.parent.id.clone(), corrupt);
    assert_eq!(observe().await, Err(error));
    f.store
        .lock()
        .sandboxes
        .insert(f.parent.id.clone(), original_parent);
    {
        let mut state = f.store.lock();
        let parent = state.sandboxes.get_mut(&f.parent.id).unwrap();
        parent.lifecycle.runtime_generation_high_water = 2;
        let runtime = parent.runtime.as_mut().unwrap();
        runtime.provision_generation = Some(2);
        runtime.boot_id = Some("b".repeat(32));
    }
    assert_eq!(observe().await.unwrap(), WorkspaceDisplacement::WaitForStop);
    assert_eq!(f.row().await, claimed);
    assert_eq!(f.operation(), lease);
    assert!(f.store.lock().workspace_effects[&claimed.id].target == pin);
    assert_eq!(f.events().await, events);
}

#[tokio::test]
async fn create_workspace_claim_orders_through_memory_store() {
    // Breadth by renewal prefix, then by which member gets the first eligible
    // claim. Replay each trace against fresh production state.
    for renewed in [false, true] {
        for next_member in ["member-a", "member-b"] {
            let f = ClaimFixture::new(true).await;
            let admission = f.operation();
            assert_eq!(admission.op_fence, 1);
            assert_eq!(admission.originating_fence(), 1);
            assert_eq!(admission.owner_member, "workspace-admission");
            let initial = f.due(0).await.remove(0);
            let events = f.events().await;
            let first = f.claim("member-a", &initial, 0, 15).await.unwrap().unwrap();
            let (lease, origin) = f.store.workspace_operation(&first).await.unwrap();
            assert_eq!(first.revision, 2);
            assert_eq!(first.work.lease.as_ref().unwrap().fence, 1);
            assert_eq!(lease.owner_member, "member-a");
            assert_eq!(lease.op_fence, 2);
            assert_eq!(origin, 1);
            assert_eq!(lease.op_id, "workspace:wks_provisioning:create");
            assert_eq!(lease.deadline_at_ms, admission.lease_until_ms + 180_000);
            f.store
                .pin_workspace_effect_target(&first, &lease, &f.parent, &[])
                .await
                .unwrap();
            let pin = f.store.lock().workspace_effects[&first.id]
                .target
                .clone()
                .unwrap();
            let expiry = if renewed {
                assert_eq!(
                    f.store
                        .renew_workspace_work(&first, &f.at(2), &f.at(17))
                        .await
                        .unwrap(),
                    Some(f.at(7))
                );
                assert_eq!(f.row().await.revision, 2);
                assert_eq!(f.operation().op_fence, 2);
                7
            } else {
                5
            };
            let held = f.row().await;
            assert_eq!(held.work.lease.as_ref().unwrap().expires_at, f.at(expiry));
            assert!(f.due(expiry - 1).await.is_empty());
            let current_lease = f.operation();
            assert_eq!(
                f.claim(next_member, &initial, expiry, 20).await.unwrap(),
                None
            );
            assert_eq!(f.row().await, held);
            assert_eq!(f.operation(), current_lease);
            let due = f.due(expiry).await.remove(0);
            let successor = f
                .claim(next_member, &due, expiry, 20)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(f.claim("member-b", &due, expiry, 20).await.unwrap(), None);
            assert_eq!(successor.revision, 3);
            let work = successor.work.lease.as_ref().unwrap();
            assert_eq!(work.fence, 2);
            assert_eq!(work.holder, next_member);
            assert_eq!(work.expires_at, f.at(expiry + 5));
            assert_eq!(successor.profile, first.profile);
            assert_eq!(successor.source, first.source);
            let (next, origin) = f.store.workspace_operation(&successor).await.unwrap();
            assert_eq!(next.op_fence, 3);
            assert_eq!(next.owner_member, next_member);
            assert_eq!(origin, 1);
            assert_eq!(next.deadline_at_ms, lease.deadline_at_ms);
            assert_eq!(next.op_id, lease.op_id);
            assert_eq!(
                next.effect_keys(first.id.as_str())
                    .supervisor_operation_key("initialize-workspace"),
                lease
                    .effect_keys(first.id.as_str())
                    .supervisor_operation_key("initialize-workspace")
            );
            assert!(f.store.lock().workspace_effects[&first.id].target.as_ref() == Some(&pin));
            assert_eq!(
                f.store
                    .renew_workspace_work(&first, &f.at(expiry + 1), &f.at(20))
                    .await
                    .unwrap(),
                None
            );
            let mut stale = first.clone();
            stale.resolved_commit = Some("b".repeat(40));
            assert_eq!(
                f.store
                    .publish_workspace_initialization(
                        &first,
                        &f.parent,
                        &lease,
                        stale,
                        &f.at(expiry)
                    )
                    .await,
                Err(SandboxStoreError::Conflict)
            );
            assert_eq!(f.row().await, successor);
            assert_eq!(f.operation(), next);
            assert_eq!(f.events().await, events);
            assert_eq!(
                f.store.get_sandbox(&f.parent.id).await.unwrap(),
                Some(f.parent.clone())
            );

            let mut initialized = successor.clone();
            initialized.resolved_commit = Some("b".repeat(40));
            // Use the current ordinary claim, owner and target. The numbered
            // write fence alone makes this otherwise valid publication stale.
            let mut old_fence = next.clone();
            old_fence.op_fence = lease.op_fence;
            assert_eq!(
                f.store
                    .publish_workspace_initialization(
                        &successor,
                        &f.parent,
                        &old_fence,
                        initialized.clone(),
                        &f.at(expiry),
                    )
                    .await,
                Err(SandboxStoreError::Conflict)
            );
            assert_eq!(f.row().await, successor);
            assert_eq!(f.operation(), next);
            assert_eq!(f.events().await, events);
            let ready = f
                .store
                .publish_workspace_initialization(
                    &successor,
                    &f.parent,
                    &next,
                    initialized,
                    &f.at(expiry),
                )
                .await
                .unwrap();
            assert_eq!(ready.status, WorkspaceStatus::Ready);
            assert_eq!(ready.revision, 4);
            assert!(ready.work.lease.is_none());
            assert_eq!(f.row().await, ready);
            assert!(f.due(expiry + 5).await.is_empty());
            let published = f.events().await;
            assert_eq!(&published[..events.len()], events.as_slice());
            assert_eq!(published.len(), events.len() + 1);
            assert_eq!(
                published.last().unwrap().kind,
                SandboxEventKind::WorkspaceReady {
                    workspace_id: first.id,
                    resolved_commit: "b".repeat(40),
                }
            );
        }
    }
}

#[tokio::test]
async fn create_workspace_memory_publication_refuses_candidate_drift() {
    let f = ClaimFixture::new(true).await;
    let initial = f.due(0).await.remove(0);
    let claimed = f.claim("member-a", &initial, 0, 15).await.unwrap().unwrap();
    let (lease, _) = f.store.workspace_operation(&claimed).await.unwrap();
    f.store
        .pin_workspace_effect_target(&claimed, &lease, &f.parent, &[])
        .await
        .unwrap();
    let pin = f.store.lock().workspace_effects[&claimed.id].target.clone();
    let events = f.events().await;
    let mut initialized = claimed.clone();
    initialized.resolved_commit = Some("B".repeat(40));
    let mut wrong_name = initialized.clone();
    wrong_name.name.push_str("-other");
    let mut wrong_path = initialized.clone();
    wrong_path.path.push_str("-other");
    let mut wrong_revision = initialized.clone();
    wrong_revision.revision += 1;
    let mut missing_commit = initialized.clone();
    missing_commit.resolved_commit = None;
    for candidate in [wrong_name, wrong_path, wrong_revision, missing_commit] {
        assert_eq!(
            f.store
                .publish_workspace_initialization(&claimed, &f.parent, &lease, candidate, &f.at(0))
                .await,
            Err(SandboxStoreError::Conflict)
        );
        assert_eq!(f.row().await, claimed);
        assert_eq!(f.operation(), lease);
        assert!(f.store.lock().workspace_effects[&claimed.id].target == pin);
        assert_eq!(f.events().await, events);
    }
    let mut invalid_commit = initialized.clone();
    invalid_commit.resolved_commit = Some("invalid".into());
    assert_eq!(
        f.store
            .publish_workspace_initialization(&claimed, &f.parent, &lease, invalid_commit, &f.at(0))
            .await,
        Err(SandboxStoreError::Corrupt(
            crate::sandbox::SandboxModelError::invalid_value("workspace.resolved_commit")
                .to_string()
        )),
    );
    assert_eq!(f.row().await, claimed);
    assert_eq!(f.operation(), lease);
    assert!(f.store.lock().workspace_effects[&claimed.id].target == pin);
    assert_eq!(f.events().await, events);
    let ready = f
        .store
        .publish_workspace_initialization(&claimed, &f.parent, &lease, initialized, &f.at(0))
        .await
        .unwrap();
    assert_eq!(ready.status, WorkspaceStatus::Ready);
    assert_eq!(ready.resolved_commit, Some("b".repeat(40)));
    assert_eq!(f.row().await, ready);
    let published = f.events().await;
    assert_eq!(&published[..events.len()], events.as_slice());
    assert_eq!(published.len(), events.len() + 1);
    assert_eq!(
        published.last().unwrap().kind,
        SandboxEventKind::WorkspaceReady {
            workspace_id: claimed.id,
            resolved_commit: "b".repeat(40),
        }
    );
}

#[tokio::test]
async fn create_workspace_memory_expiry_fence_updates_only_current_phase() {
    let f = ClaimFixture::new(true).await;
    let initial = f.due(0).await.remove(0);
    let claimed = f.claim("member-a", &initial, 0, 15).await.unwrap().unwrap();
    let (lease, _) = f.store.workspace_operation(&claimed).await.unwrap();
    let events = f.events().await;
    assert_eq!(
        f.store
            .fence_expired_workspace_effect(&claimed, &lease)
            .await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(f.operation(), lease);
    assert_eq!(f.row().await, claimed);
    assert_eq!(f.events().await, events);
    f.store
        .lock()
        .workspace_effects
        .get_mut(&claimed.id)
        .unwrap()
        .lease
        .deadline_at_ms = workspace_clock_ms().unwrap();
    let expired = f.operation();
    f.store
        .fence_expired_workspace_effect(&claimed, &expired)
        .await
        .unwrap();
    let mut fenced = expired;
    fenced.phase = OpExecPhase::FencingRollback;
    assert_eq!(f.operation(), fenced);
    assert_eq!(
        f.store
            .fence_expired_workspace_effect(&claimed, &fenced)
            .await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(f.row().await, claimed);
    assert_eq!(f.events().await, events);
}

#[tokio::test]
async fn create_workspace_memory_discard_keeps_original_effect_on_transition_failure() {
    let f = ClaimFixture::new(true).await;
    let initial = f.due(0).await.remove(0);
    let claimed = f.claim("member-a", &initial, 0, 15).await.unwrap().unwrap();
    let (lease, _) = f.store.workspace_operation(&claimed).await.unwrap();
    f.store
        .pin_workspace_effect_target(&claimed, &lease, &f.parent, &[])
        .await
        .unwrap();
    let pin = f.store.lock().workspace_effects[&claimed.id].target.clone();
    let events = f.events().await;
    let mut exhausted = claimed.clone();
    exhausted.revision = u64::MAX;
    f.store
        .lock()
        .workspaces
        .insert(claimed.id.clone(), exhausted.clone());
    assert_eq!(
        f.store
            .publish_workspace_initialization_discard(&exhausted, &f.parent, &lease, &f.at(0))
            .await,
        Err(SandboxStoreError::Corrupt(
            crate::sandbox::SandboxModelError::invalid_value("workspace.revision").to_string()
        )),
    );
    assert_eq!(f.row().await, exhausted);
    assert_eq!(f.operation(), lease);
    assert_eq!(f.events().await, events);
    {
        let state = f.store.lock();
        let effect = &state.workspace_effects[&claimed.id];
        assert!(effect.discarded_initialization.is_none());
        assert!(effect.target == pin);
    }
    f.store
        .lock()
        .workspaces
        .insert(claimed.id.clone(), claimed.clone());
    let failed = f
        .store
        .publish_workspace_initialization_discard(&claimed, &f.parent, &lease, &f.at(0))
        .await
        .unwrap();
    assert_eq!(failed.status, WorkspaceStatus::Failed);
    assert_eq!(failed.revision, claimed.revision + 1);
    assert_eq!(f.row().await, failed);
    {
        let state = f.store.lock();
        let effect = &state.workspace_effects[&claimed.id];
        assert_eq!(effect.lease, lease);
        assert!(effect.target == pin);
        assert_eq!(
            effect.discarded_initialization,
            Some((lease.op_id.clone(), lease.op_fence))
        );
    }
    let published = f.events().await;
    assert_eq!(&published[..events.len()], events.as_slice());
    assert_eq!(published.len(), events.len() + 1);
    assert_eq!(
        published.last().unwrap().kind,
        SandboxEventKind::WorkspaceFailed {
            workspace_id: claimed.id,
            failure: failed.failed.unwrap(),
        }
    );
}

#[tokio::test]
async fn create_workspace_memory_publication_preserves_target_refusal_order() {
    let f = ClaimFixture::new(true).await;
    let initial = f.due(0).await.remove(0);
    let claimed = f.claim("member-a", &initial, 0, 15).await.unwrap().unwrap();
    let (lease, _) = f.store.workspace_operation(&claimed).await.unwrap();
    f.store
        .pin_workspace_effect_target(&claimed, &lease, &f.parent, &[])
        .await
        .unwrap();
    let pin = f.store.lock().workspace_effects[&claimed.id].target.clone();
    let events = f.events().await;
    let mut initialized = claimed.clone();
    initialized.resolved_commit = Some("b".repeat(40));
    let mut corrupt = f.parent.clone();
    corrupt
        .lifecycle
        .home
        .as_mut()
        .unwrap()
        .receipt
        .as_mut()
        .unwrap()
        .request_sha256 = "foreign".into();
    let Err(corrupt_error) = WorkspaceEffectTarget::from_parent(&claimed, &corrupt) else {
        panic!("the stored Home receipt must refuse its mismatched request digest");
    };
    assert!(matches!(corrupt_error, SandboxStoreError::Corrupt(_)));
    let mut changed_parent = f.parent.clone();
    changed_parent.revision += 1;
    f.store
        .lock()
        .sandboxes
        .insert(f.parent.id.clone(), corrupt.clone());
    // A corrupt actual target wins before even a changed parent witness.
    assert_eq!(
        f.store
            .publish_workspace_initialization(
                &claimed,
                &changed_parent,
                &lease,
                initialized.clone(),
                &f.at(0)
            )
            .await,
        Err(corrupt_error.clone())
    );
    f.store
        .lock()
        .sandboxes
        .insert(f.parent.id.clone(), f.parent.clone());
    let mut changed_and_corrupt = corrupt.clone();
    changed_and_corrupt.revision += 1;
    // A changed parent now wins before attempting the supplied Home identity.
    assert_eq!(
        f.store
            .publish_workspace_initialization(
                &claimed,
                &changed_and_corrupt,
                &lease,
                initialized.clone(),
                &f.at(0)
            )
            .await,
        Err(SandboxStoreError::Conflict)
    );
    // With matching parent custody, the supplied target's own error is retained.
    assert_eq!(
        f.store
            .publish_workspace_initialization(
                &claimed,
                &corrupt,
                &lease,
                initialized.clone(),
                &f.at(0)
            )
            .await,
        Err(corrupt_error)
    );
    assert_eq!(f.row().await, claimed);
    assert_eq!(f.operation(), lease);
    assert!(f.store.lock().workspace_effects[&claimed.id].target == pin);
    assert_eq!(f.events().await, events);
}

#[tokio::test]
async fn create_workspace_memory_missing_child_precedes_missing_parent() {
    let f = ClaimFixture::new(false).await;
    let events = f.events().await;
    let missing = WorkspaceId("wks_missing_claim".into());
    f.store.lock().sandboxes.remove(&f.parent.id).unwrap();

    assert_eq!(
        f.store
            .claim_workspace_work(
                &missing,
                "member-a",
                "unreadable".into(),
                "unreadable".into(),
            )
            .await,
        Ok(None)
    );
    assert_eq!(
        f.store
            .claim_workspace_work(
                &f.proposed.id,
                "member-a",
                "unreadable".into(),
                "unreadable".into(),
            )
            .await,
        Err(SandboxStoreError::NotFound)
    );
    assert_eq!(f.row().await, f.proposed);
    let state = f.store.lock();
    assert!(!state.workspace_effects.contains_key(&missing));
    assert!(!state.workspace_effects.contains_key(&f.proposed.id));
    drop(state);
    assert_eq!(f.events().await, events);
}

#[tokio::test]
async fn create_workspace_live_memory_claim_resumes_only_the_same_member() {
    let f = ClaimFixture::new(false).await;
    let initial = f.due(0).await.remove(0);
    let first = f.claim("member-a", &initial, 0, 2).await.unwrap().unwrap();
    let (lease, origin) = f.store.workspace_operation(&first).await.unwrap();
    assert_eq!(lease.op_id, "workspace:wks_provisioning:create");
    assert_eq!(lease.op_fence, 1);
    assert_eq!(origin, 1);
    let due = f.due(2).await.remove(0);
    assert_eq!(f.claim("member-b", &due, 2, 15).await.unwrap(), None);
    assert_eq!(f.row().await, first);
    assert_eq!(f.operation(), lease);
    let resumed = f.claim("member-a", &due, 2, 15).await.unwrap().unwrap();
    assert_eq!(resumed.revision, 3);
    let work = resumed.work.lease.unwrap();
    assert_eq!(work.fence, 2);
    assert_eq!(work.expires_at, f.at(5));
    assert_eq!(f.operation(), lease);
}

#[tokio::test]
async fn create_workspace_memory_declines_before_lease_conflict_and_commits_neither_lease() {
    let f = ClaimFixture::new(true).await;
    let candidate = f.due(0).await.remove(0);
    {
        let mut state = f.store.lock();
        state
            .workspace_effects
            .get_mut(&f.proposed.id)
            .unwrap()
            .lease
            .op_fence = i64::MAX as u64;
        state.sandboxes.get_mut(&f.parent.id).unwrap().status = SandboxStatus::Rotating;
    }
    let before = f.operation();
    let events = f.events().await;
    assert_eq!(f.claim("member-a", &candidate, 0, 15).await.unwrap(), None);
    f.store
        .lock()
        .sandboxes
        .insert(f.parent.id.clone(), f.parent.clone());
    assert_eq!(
        f.claim("member-a", &candidate, 0, 15).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(f.row().await, f.proposed);
    assert_eq!(f.operation(), before);
    assert_eq!(f.events().await, events);
}

async fn claimed_workspace() -> (ClaimFixture, Workspace, ActiveOpLease) {
    let f = ClaimFixture::new(true).await;
    let initial = f.due(0).await.remove(0);
    let claimed = f.claim("member-a", &initial, 0, 15).await.unwrap().unwrap();
    let (lease, _) = f.store.workspace_operation(&claimed).await.unwrap();
    (f, claimed, lease)
}

#[tokio::test]
async fn check_memory_claim_requires_the_stored_effect_workspace_and_content() {
    let (f, claimed, _) = claimed_workspace().await;
    let now = super::workspace_clock_ms().unwrap();
    {
        let state = f.store.lock();
        assert!(super::check_memory_claim(&state, &claimed, now).is_ok());
        let mut renamed = claimed.clone();
        renamed.name = "renamed-workspace".into();
        assert_eq!(
            super::check_memory_claim(&state, &renamed, now).err(),
            Some(SandboxStoreError::Conflict),
        );
    }
    {
        let mut state = f.store.lock();
        state.workspace_effects.remove(&claimed.id);
        assert_eq!(
            super::check_memory_claim(&state, &claimed, now).err(),
            Some(SandboxStoreError::Conflict),
        );
    }

    let (f, claimed, _) = claimed_workspace().await;
    let now = super::workspace_clock_ms().unwrap();
    let mut state = f.store.lock();
    state.workspaces.remove(&claimed.id);
    assert_eq!(
        super::check_memory_claim(&state, &claimed, now).err(),
        Some(SandboxStoreError::NotFound),
    );
}

#[tokio::test]
async fn check_memory_operation_requires_the_exact_numbered_lease() {
    let (f, claimed, lease) = claimed_workspace().await;
    let now = super::workspace_clock_ms().unwrap();
    let state = f.store.lock();
    assert!(super::check_memory_operation(&state, &claimed, &lease, now).is_ok());
    let mut later_fence = lease.clone();
    later_fence.op_fence = later_fence.op_fence.saturating_add(1);
    assert_eq!(
        super::check_memory_operation(&state, &claimed, &later_fence, now).err(),
        Some(SandboxStoreError::Conflict),
    );
}

#[tokio::test]
async fn authorize_memory_publication_requires_the_pinned_target_and_parent() {
    let (f, claimed, lease) = claimed_workspace().await;
    {
        let state = f.store.lock();
        let now = super::workspace_clock_ms().unwrap();
        assert_eq!(
            super::authorize_memory_publication(&state, &claimed, &f.parent, &lease, now).err(),
            Some(SandboxStoreError::Conflict),
        );
    }
    f.store
        .pin_workspace_effect_target(&claimed, &lease, &f.parent, &[])
        .await
        .unwrap();
    let state = f.store.lock();
    let now = super::workspace_clock_ms().unwrap();
    assert!(super::authorize_memory_publication(&state, &claimed, &f.parent, &lease, now).is_ok());
    let mut drifted = f.parent.clone();
    drifted.revision = drifted.revision.saturating_add(1);
    assert_eq!(
        super::authorize_memory_publication(&state, &claimed, &drifted, &lease, now).err(),
        Some(SandboxStoreError::Conflict),
    );
}
