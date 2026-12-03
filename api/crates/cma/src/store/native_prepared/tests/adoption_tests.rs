use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn native_prepared_atomic_lifecycle_claim_is_exclusive_replayable_and_preserves_authority() {
    let (client, name, store) = database().await;
    open_ready_fixture::install_admission_routing(&store);
    let plan = plan();
    store
        .reconcile_native_prepared_target(Some(&plan), 1, NOW)
        .await
        .unwrap();
    let record = publish_ready(&store).await;
    let request = record
        .payload
        .home
        .as_ref()
        .unwrap()
        .native_pool
        .as_ref()
        .unwrap()
        .request
        .clone();
    assert!(exact_claim_authority(&store, &request).await);
    let mut foreign = request.clone();
    foreign.pool.uid = "replacement".into();
    assert!(!exact_claim_authority(&store, &foreign).await);
    let a = admission(&store, &plan, "owner-a", "a").await;
    let b = admission(&store, &plan, "owner-b", "b").await;
    let (ra, rb) = tokio::join!(
        admit_at(&store, a.clone(), NOW),
        admit_at(&store, b.clone(), NOW)
    );
    let (created_a, created_b) = match (ra.unwrap(), rb.unwrap()) {
        (SandboxAdmissionResult::Created(a), SandboxAdmissionResult::Created(b)) => (a, b),
        _ => panic!("both fresh"),
    };
    assert_ne!(created_a.id, created_b.id);
    let (warm, request) = if created_a.runtime.is_some() {
        (created_a, a)
    } else {
        (created_b, b)
    };
    assert_eq!(warm.id, record.payload.id);
    let warm_fence = ready_receiver_token(&record).get_i64("fence").unwrap() as u64;
    let owned_lease = warm.operation_lease().expect("prepared Create authority");
    assert_eq!(owned_lease.op_fence, warm_fence + 1);
    assert_eq!(owned_lease.originating_fence(), owned_lease.op_fence);
    assert_eq!(warm.owner, request.sandbox.owner);
    assert_eq!(warm.profile, request.sandbox.profile);
    assert!(!warm.credential.delivered);
    assert!(warm.credential.current.is_none());
    assert!(
        !exact_claim_authority(
            &store,
            &record
                .payload
                .home
                .as_ref()
                .unwrap()
                .native_pool
                .as_ref()
                .unwrap()
                .request
        )
        .await
    );

    assert_eq!(
        store.get_sandbox(&warm.id).await.unwrap().unwrap(),
        warm,
        "fresh owned authority follows Claimed read"
    );
    let SandboxAdmissionResult::Existing(replay) = admit_at(&store, request, NOW).await.unwrap()
    else {
        panic!("same operation replays")
    };
    assert_eq!(replay, warm);
    assert_eq!(
        records(&store)
            .await
            .iter()
            .filter(|r| r.ownership.is_some())
            .count(),
        1
    );
    assert!(store
        .consumed_native_prepared_for_sandbox(&warm.id)
        .await
        .unwrap()
        .is_some());
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn native_prepared_adoption_waits_for_parent_and_tool_marker_requires_exact_receipt() {
    use base64::Engine as _;
    use layer3_adapter::hosted::HostedAccessToolSource;
    let (client, name, store) = database().await;
    open_ready_fixture::install_admission_routing(&store);
    let plan = plan();
    store
        .reconcile_native_prepared_target(Some(&plan), 1, NOW)
        .await
        .unwrap();
    let record = publish_ready(&store).await;
    let request = admission(&store, &plan, "owner", "adoption").await;
    let SandboxOrigin::Lifecycle { operation_id } = request.sandbox.origin.clone() else {
        unreachable!()
    };
    let parent = admit_retained_prepared_parent(&store, request).await;
    let (_, profile) = actual_profiles(&plan);
    let mut candidate = crate::store::agent_access_fixtures::workspace(&parent, "prepared");
    candidate.profile = profile;
    candidate.origin = WorkspaceOrigin::SandboxProfile { index: 0 };
    candidate.name = "workspace".into();
    candidate.path = "/home/cma/workspace".into();
    candidate.status = WorkspaceStatus::Preparing;
    candidate.resolved_commit = None;
    candidate.ready_at = None;
    candidate.work = WorkspaceWorkState::new(NOW.into());
    let WorkspaceAdmissionResult::Created(mut workspace) = store
        .admit_workspace(WorkspaceAdmission {
            binding: None,
            workspace: candidate,
            kind: WorkspaceAdmissionKind::SandboxProfile,
            event_at: NOW.into(),
        })
        .await
        .unwrap()
    else {
        panic!("fresh workspace")
    };
    assert_eq!(workspace.id, record.payload.workspaces[0].id);
    let mut input = crate::store::agent_access_fixtures::admission(&workspace, "prepared");
    input.profile.content = plan.warm.workspaces[0].agents[0].content.clone();
    input.profile.digest = content_digest(&input.profile.content).unwrap();
    input.origin = AgentOrigin::Lifecycle { operation_id };
    input.creation_key = format!("lifecycle:{}", content_digest(&input.origin).unwrap());
    assert!(matches!(
        store.admit_agent(input.clone()).await,
        Err(SandboxStoreError::SandboxNotReady)
    ));
    assert_eq!(parent.status, SandboxStatus::Provisioning);
    let mut parent = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    let previous = parent.revision;
    parent.credential = crate::store::agent_access_fixtures::sandbox("prepared").credential;
    parent.revision += 1;
    store.save_sandbox(previous, parent.clone()).await.unwrap();
    assert!(workspace.profile_bootstrap_is_ready(&parent));

    workspace.status = WorkspaceStatus::Ready;
    workspace.resolved_commit = record.payload.workspaces[0].resolved_commit.clone();
    workspace.ready_at = Some(NOW.into());
    workspace.revision += 1;
    store
        .save_workspace(workspace.revision - 1, workspace.clone())
        .await
        .unwrap();
    let mut parent = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    let previous = parent.revision;
    parent.status = SandboxStatus::Active;
    parent.work.settle(NOW.into());
    parent.revision += 1;
    store.save_sandbox(previous, parent.clone()).await.unwrap();
    let admitted = store.admit_agent(input.clone()).await.unwrap();
    let agent = admitted.creation().agent.clone();
    assert_eq!(agent.id, record.payload.workspaces[0].agents[0].id);
    assert_eq!(
        agent.work.warm_conversation_id.as_deref(),
        Some("prepared-session")
    );
    let admitted_agent = store.get_agent(&agent.id).await.unwrap().unwrap();
    let admission_lease = admitted_agent.operation_lease().unwrap();
    assert_eq!(
        admission_lease.op_kind,
        layer2_core::sandbox::lifecycle::MajorOpKind::StartAgent
    );
    assert_eq!(admission_lease.op_fence, 1);
    assert_eq!(
        store.admit_agent(input).await.unwrap().creation().agent.id,
        agent.id
    );
    let agent =
        open_ready_fixture::seed_startup_custody(&store, &agent, "prepared-worker", 2).await;
    let snapshot = store.agent_provenance_snapshot(&agent.id).await.unwrap();
    let open = layer3_adapter::AgentOpenRequest::new(
        format!("agent:{}:open:v1", agent.id),
        crate::sandbox::runtime_options(
            &agent,
            &parent,
            snapshot.resource.lineage.worktree.as_ref().unwrap(),
        ),
        None,
    );
    let runtime =
        layer3_adapter::RuntimeHandle(parent.runtime.as_ref().unwrap().runtime_id.clone());
    let encryption = crate::store::AuthEncryptionKey::from_base64(
        &base64::engine::general_purpose::STANDARD.encode([9; 32]),
    )
    .unwrap();
    let store = std::sync::Arc::new(store);
    let source = crate::store::agent_access_tools::MongoAgentAccessToolSource::new(
        store.clone(),
        "https://control.example.test",
        &encryption,
    )
    .unwrap();
    let binding = source.resolve(&runtime, &open, 2).await.unwrap().unwrap();
    assert!(source
        .confirm_open(&binding, "wrong-conversation")
        .await
        .is_err());
    source
        .confirm_open(&binding, "prepared-session")
        .await
        .unwrap();
    source
        .confirm_open(&binding, "prepared-session")
        .await
        .unwrap();
    // Independent recovery recomputes the ordinary retained receipt after successful handoff.
    let reopened = source.resolve(&runtime, &open, 2).await.unwrap().unwrap();
    assert_ne!(binding, reopened);
    source
        .confirm_open(&reopened, "prepared-session")
        .await
        .unwrap();
    let mut changed = snapshot.clone();
    changed
        .resource
        .lineage
        .agent
        .as_mut()
        .unwrap()
        .work
        .warm_conversation_id = Some("foreign".into());
    let mut session = client.start_session().await.unwrap();
    assert!(
        super::prepared_conversation(&store, &changed, &open, &mut session)
            .await
            .is_err()
    );
    changed = snapshot.clone();
    changed
        .resource
        .lineage
        .sandbox
        .runtime
        .as_mut()
        .unwrap()
        .boot_id = Some("c".repeat(32));
    assert!(
        super::prepared_conversation(&store, &changed, &open, &mut session)
            .await
            .unwrap()
            .is_none()
    );
    client.database(&name).drop().await.unwrap();
}

// A parent admitted before atomic child transfer can still have its original
// Prepared Workspace and Agent adopted by separate admissions.
pub(super) async fn admit_retained_prepared_parent(
    store: &MongoSandboxStore,
    request: SandboxAdmission,
) -> Sandbox {
    use crate::store::sandbox_admission::atomic_create::{
        create_admission_context, insert_create_with_guard,
    };
    use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
    use mongodb::bson::DateTime;

    let mut parent = request.sandbox;
    let mut session = store.client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    let claim = super::super::claim_ready(store, &mut parent, NOW, &mut session).await;
    let Ok(super::super::ClaimOutcome::Claimed {
        warm_receiver_fence,
    }) = claim
    else {
        panic!("expected a fresh retained Prepared parent");
    };
    let admitted_at = DateTime::now();
    let context =
        create_admission_context(store, &parent, true, Some(warm_receiver_fence), admitted_at)
            .unwrap();
    let event = SandboxEvent {
        sandbox_id: parent.id.clone(),
        seq: 1,
        appended_at: request.event_at,
        kind: SandboxEventKind::Created,
    };
    let row = crate::store::sandboxes::admitted_sandbox_document(
        &parent,
        event.seq,
        &request.name,
        &request.admission_fingerprint,
    )
    .unwrap();
    assert!(insert_create_with_guard(
        store,
        &mut session,
        &parent,
        &context,
        row,
        Some(warm_receiver_fence),
        admitted_at.timestamp_millis(),
    )
    .await
    .is_ok());
    store
        .sandbox_events
        .insert_one(crate::store::sandbox_events::event_document(&event).unwrap())
        .session(&mut session)
        .await
        .unwrap();
    assert!(
        crate::store::sandbox_usage::lifecycle_event(store, &mut session, &event, None)
            .await
            .is_ok()
    );
    assert!(matches!(
        commit_transaction(&mut session).await,
        CommitOutcome::Committed
    ));
    store.get_sandbox(&parent.id).await.unwrap().unwrap()
}
