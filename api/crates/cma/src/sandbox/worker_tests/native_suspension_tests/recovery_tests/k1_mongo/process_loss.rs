use super::*;

/// Item 34: process loss keeps the object, Home and conversations across every
/// worker restart, audited at each numbered operation.
pub(super) async fn retains_object_home_and_conversations_across_every_worker_restart() {
    use layer2_core::sandbox::store::{SandboxEventStore, WorktreeStore};

    let (mut fixture, active) = active_native().await;
    let agent = fixture.prepare_agent(&active, SystemTime::now(), 1).await;
    let workspace = fixture
        .store
        .get_workspace(&agent.workspace_id)
        .await
        .unwrap()
        .unwrap();
    let worktree = fixture
        .store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let original = fixture.backend().snapshot().await;
    let before_events = fixture
        .store
        .sandbox_events(&active.id, 0, 200)
        .await
        .unwrap();
    let before_observation = SystemTime::now();
    fixture.backend().lose_process().await;
    let recovering = observe_loss(&fixture, &active).await;
    let completed_observation = SystemTime::now();
    let interruption = recovering.lifecycle.interruption.as_ref().unwrap();
    assert_eq!(
        interruption.cause,
        layer2_core::sandbox::SandboxInterruptionCause::RuntimeUnavailable
    );
    assert!(
        (rfc3339_at(before_observation)..=rfc3339_at(completed_observation))
            .contains(&interruption.detected_at)
    );
    assert_eq!(
        interruption.memory_limit_mib,
        active.profile.content.memory_mib
    );
    let expected_interruption = layer2_core::sandbox::SandboxInterruption {
        cause: layer2_core::sandbox::SandboxInterruptionCause::RuntimeUnavailable,
        detected_at: interruption.detected_at.clone(),
        memory_limit_mib: active.profile.content.memory_mib,
    };
    assert_eq!(interruption, &expected_interruption);
    let original_claim = fixture.context(&active.id).await;
    assert_eq!(original_claim.lease.op_kind, MajorOpKind::ReviveSandbox);
    let mut business_record = recovering.clone();
    business_record.hydrate_operation_lease(None);
    assert_eq!(
        serde_json::from_slice::<Sandbox>(&serde_json::to_vec(&recovering).unwrap()).unwrap(),
        business_record,
    );
    let database = fixture.database();
    let persisted = database
        .collection::<Document>("sandboxes")
        .find_one(doc! { "_id": active.id.as_str() })
        .await
        .unwrap()
        .unwrap();
    let persisted_lease: layer2_core::sandbox::lifecycle::ActiveOpLease =
        mongodb::bson::deserialize_from_document(
            persisted.get_document("op_lease").unwrap().clone(),
        )
        .unwrap();
    assert_eq!(persisted_lease, original_claim.lease);
    assert_eq!(recovering.operation_lease(), Some(&persisted_lease));
    let replica = MongoSandboxStore::open(database.client(), database.name())
        .await
        .unwrap();
    assert_eq!(
        replica.get_sandbox(&active.id).await.unwrap(),
        Some(recovering.clone())
    );
    let loss_events = recovery_audit::assert_loss(
        &replica,
        &active.id,
        &persisted,
        &expected_interruption,
        &before_events,
    )
    .await;
    assert_eq!(
        fixture
            .store
            .get_agent(&agent.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        AgentStatus::Paused
    );

    // The provider lost compute but retained the same allocation and Home.
    // The next worker must reconfirm the stopped source under the loss-issued
    // operation before it can apply and replay Resume.
    fixture.backend().lose_resume.store(true, Ordering::SeqCst);
    let due = SystemTime::UNIX_EPOCH
        + Duration::from_millis(u64::try_from(original_claim.lease.lease_until_ms).unwrap());
    if let Ok(wait) = due.duration_since(SystemTime::now()) {
        tokio::time::sleep(wait + Duration::from_millis(10)).await;
    }
    let newer = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    fixture.step(&active.id, SystemTime::now(), &newer).await;
    assert!(!fixture.backend().lose_resume.load(Ordering::SeqCst));
    let awaiting_reply = fixture.stored(&active.id).await;
    assert_eq!(awaiting_reply.status, SandboxStatus::Reviving);
    assert_eq!(awaiting_reply.lifecycle.home, active.lifecycle.home);
    assert_eq!(
        awaiting_reply.lifecycle.interruption,
        Some(expected_interruption.clone())
    );
    assert_eq!(
        awaiting_reply.in_flight_operation().unwrap().op_id,
        original_claim.lease.op_id
    );
    let resumed = fixture
        .drive(&active.id, SandboxStatus::Active, &newer)
        .await;
    let before = active.runtime.as_ref().unwrap();
    let after = resumed.runtime.as_ref().unwrap();
    assert_eq!(after.runtime_id, before.runtime_id);
    assert_eq!(after.runtime_version, before.runtime_version);
    assert!(after.provision_generation > before.provision_generation);
    assert_ne!(after.boot_id, before.boot_id);
    assert_eq!(
        resumed.operation_lease().unwrap().op_id,
        original_claim.lease.op_id
    );
    assert_eq!(resumed.lifecycle.home, active.lifecycle.home);
    assert!(resumed.lifecycle.interruption.is_none());
    assert!(resumed.lifecycle.suspended_runtime.is_none());
    recovery_audit::assert_completion(
        &database,
        &replica,
        &resumed,
        &original_claim.lease,
        &loss_events,
        &agent.id,
    )
    .await;
    let restored = fixture.store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(restored.status, AgentStatus::Ready);
    assert_eq!(
        restored.conversation.conversation_id,
        agent.conversation.conversation_id
    );
    assert_eq!(
        fixture.store.get_workspace(&workspace.id).await.unwrap(),
        Some(workspace)
    );
    assert_eq!(
        fixture.store.get_worktree(&worktree.id).await.unwrap(),
        Some(worktree)
    );
    let snapshot = fixture.backend().snapshot().await;
    assert_eq!(snapshot.workspaces, original.workspaces);
    assert_eq!(snapshot.worktrees, original.worktrees);
    assert_eq!(snapshot.homes, original.homes);
    let calls = fixture.backend().calls.snapshot();
    for operation in ["create", "resume"] {
        assert_eq!(
            calls
                .iter()
                .filter(|call| call.as_str() == operation)
                .count(),
            1,
            "{calls:?}"
        );
    }
    assert!(calls
        .iter()
        .any(|call| call == "verify-suspended" || call == "inspect-retained-predecessor"));
    assert!(calls.contains(&"resume-replay".into()));
    assert!(!calls.contains(&"delete-retained".into()));
    fixture.finish().await;
}
