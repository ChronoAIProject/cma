use super::*;
use crate::sandbox::store::{
    BindingSandboxRetirement, BindingSandboxRetirementRole, SandboxEventStore, SandboxStoreError,
    SandboxTransactionStore,
};

#[tokio::test]
async fn absent_conversation_delete_commits_a_retiring_tombstone_while_admission_is_stopped() {
    use crate::admission::AdmissionControlStore;
    let f = fixture();
    let binding = f.ready().await;
    f.store
        .change(
            0,
            &SubjectId::new("operator"),
            "contain incident",
            true,
            100,
        )
        .await
        .unwrap();
    let id = "conversation_absent";
    f.service
        .retire_conversation(&f.caller, &binding.binding_id, id)
        .await
        .unwrap();
    let tombstone = f
        .store
        .binding_conversation(&binding.binding_id, binding.generation, id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(tombstone.state, BindingConversationState::Retiring);
    assert_eq!(tombstone.revision, 1);
    assert!(f
        .store
        .get_agent(&tombstone.agent_id)
        .await
        .unwrap()
        .is_none());
    f.service
        .retire_conversation(&f.caller, &binding.binding_id, id)
        .await
        .unwrap();
    assert_eq!(
        f.store
            .binding_conversation(&binding.binding_id, binding.generation, id)
            .await
            .unwrap(),
        Some(tombstone.clone())
    );
    assert_eq!(
        f.store
            .pending_binding_conversations(None, 100)
            .await
            .unwrap(),
        [tombstone]
    );
    f.store
        .change(1, &SubjectId::new("operator"), "resolved", false, 101)
        .await
        .unwrap();
    assert!(matches!(
        f.service
            .ensure_conversation(&f.caller, &binding.binding_id, id)
            .await,
        Err(BindingError::Conflict)
    ));
}

#[tokio::test]
async fn binding_retirement_fences_paused_parent_before_waiting_for_conversations() {
    let f = fixture();
    let binding = f.ready().await;
    let (conversation, _) = f
        .service
        .ensure_conversation(&f.caller, "binding-one", "conversation_one")
        .await
        .unwrap();
    f.service
        .reconcile_conversation(&binding, &conversation)
        .await
        .unwrap();
    let mut sandbox = f
        .store
        .get_sandbox(&binding.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let revision = sandbox.revision;
    sandbox.status = SandboxStatus::Paused;
    sandbox.lifecycle.checkpoints.latest = Some(
        crate::sandbox::lifecycle_test_support::checkpoint(1, &crate::now_rfc3339()),
    );
    sandbox.revision += 1;
    f.store.save_sandbox(revision, sandbox).await.unwrap();
    f.service.retire(&f.caller, "binding-one").await.unwrap();
    let retiring = f.binding().await;
    f.service.reconcile_binding(&retiring).await.unwrap();
    let parent = f
        .store
        .get_sandbox(&binding.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(parent.status, SandboxStatus::Retiring);
    let lease = parent
        .operation_lease()
        .expect("retirement keeps its operation lease");
    assert_eq!(
        lease.op_kind,
        crate::sandbox::lifecycle::MajorOpKind::RetireSandbox
    );
    let (role, operation_id) = retiring.sandbox_retirement_authority(&parent.id).unwrap();
    assert_eq!(role, BindingSandboxRetirementRole::Current);
    assert_eq!(lease.op_id, operation_id);
    let owner_operation_id = crate::DeterministicKeyTree::ingress_scope_key(
        parent.owner.as_str(),
        "retire_sandbox",
        parent.id.as_str(),
    );
    assert_ne!(lease.op_id, owner_operation_id);
    let mut cleanup = retiring.clone();
    cleanup.work = BindingWork::RetireCurrentSandbox;
    cleanup.advance_revision(crate::now_rfc3339()).unwrap();
    assert_eq!(
        cleanup.sandbox_retirement_authority(&parent.id).unwrap(),
        (role, operation_id)
    );
    assert!(parent.revive_eligibility().is_err());
    assert_eq!(
        f.binding().await.work,
        BindingWork::RetireCurrentConversations
    );
    assert_eq!(
        f.store
            .binding_conversation("binding-one", 1, "conversation_one")
            .await
            .unwrap()
            .unwrap()
            .state,
        BindingConversationState::Retiring
    );
    assert!(f
        .custody
        .keys
        .lock()
        .unwrap()
        .contains_key(&binding.sandbox_id));
}

#[tokio::test]
async fn binding_retirement_store_rejects_a_revision_change_after_inspection() {
    let f = fixture();
    let binding = f.ready().await;
    let (conversation, _) = f
        .service
        .ensure_conversation(&f.caller, &binding.binding_id, "conversation_one")
        .await
        .unwrap();
    f.service
        .reconcile_conversation(&binding, &conversation)
        .await
        .unwrap();
    f.service
        .retire(&f.caller, &binding.binding_id)
        .await
        .unwrap();
    let retiring = f.binding().await;
    let sandbox = f
        .store
        .get_sandbox(&binding.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let workspace = f
        .store
        .get_workspace(&binding.workspace_id)
        .await
        .unwrap()
        .unwrap();
    let worktree = f
        .store
        .get_worktree(&conversation.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let agent = f
        .store
        .get_agent(&conversation.agent_id)
        .await
        .unwrap()
        .unwrap();
    let capacity = f.store.owner_capacity(&binding.owner).await.unwrap();
    let events = f.store.sandbox_events(&sandbox.id, 0, 20).await.unwrap();
    let keys = f.custody.keys.lock().unwrap().clone();
    let (role, operation_id) = retiring.sandbox_retirement_authority(&sandbox.id).unwrap();
    let request = BindingSandboxRetirement {
        binding: BindingAdmissionFence::environment(&retiring),
        role,
        sandbox: sandbox.clone(),
        operation_id,
        requested_at: crate::now_rfc3339(),
    };
    request
        .require_binding_authority(&retiring, &sandbox)
        .unwrap();
    let mut wrong_role = request.clone();
    wrong_role.role = BindingSandboxRetirementRole::Previous;
    assert_eq!(
        wrong_role.require_binding_authority(&retiring, &sandbox),
        Err(SandboxStoreError::Conflict)
    );
    let mut wrong_operation = request.clone();
    wrong_operation.operation_id.push('x');
    assert_eq!(
        wrong_operation.require_binding_authority(&retiring, &sandbox),
        Err(SandboxStoreError::Conflict)
    );

    let mut newer = retiring.clone();
    newer.advance_revision(crate::now_rfc3339()).unwrap();
    f.store
        .save_binding(Some(retiring.revision), newer)
        .await
        .unwrap();
    assert!(matches!(
        f.store.retire_binding_sandbox(&request).await,
        Err(SandboxStoreError::Conflict)
    ));
    assert_eq!(
        f.store.get_sandbox(&sandbox.id).await.unwrap(),
        Some(sandbox.clone())
    );
    assert_eq!(
        f.store.get_workspace(&workspace.id).await.unwrap(),
        Some(workspace.clone())
    );
    assert_eq!(
        f.store.sandbox_events(&sandbox.id, 0, 20).await.unwrap(),
        events
    );
    assert_eq!(
        f.store.get_worktree(&worktree.id).await.unwrap(),
        Some(worktree.clone())
    );
    assert_eq!(
        f.store.get_agent(&agent.id).await.unwrap(),
        Some(agent.clone())
    );
    let after = f.store.owner_capacity(&binding.owner).await.unwrap();
    assert_eq!(after.counts, capacity.counts);
    assert_eq!(after.retiring_released, capacity.retiring_released);
    assert_eq!(*f.custody.keys.lock().unwrap(), keys);
}

#[tokio::test]
async fn binding_retirement_rejects_stale_revision_and_foreign_credential_ownership() {
    for wrong_source in [false, true] {
        let f = fixture();
        let binding = f.ready().await;
        f.service.retire(&f.caller, "binding-one").await.unwrap();
        let retiring = f.binding().await;
        let sandbox = f
            .store
            .get_sandbox(&binding.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        if wrong_source {
            let mut foreign = retiring.clone();
            foreign.tool_endpoint = Some("https://another.example/tools".into());
            assert!(f
                .service
                .resources
                .sandboxes
                .retire_for_binding(&foreign, &binding.sandbox_id)
                .await
                .is_err());
        } else {
            let mut newer = retiring.clone();
            newer.advance_revision(crate::now_rfc3339()).unwrap();
            f.store
                .save_binding(Some(retiring.revision), newer)
                .await
                .unwrap();
            assert!(f.service.reconcile_binding(&retiring).await.is_err());
        }
        assert_eq!(
            f.store
                .get_sandbox(&binding.sandbox_id)
                .await
                .unwrap()
                .unwrap(),
            sandbox
        );
    }
}

#[tokio::test]
async fn retired_binding_preparation_reuses_child_identities_for_the_same_admission() {
    let f = fixture();
    let binding = f.ready().await;
    let mut sandbox = f
        .store
        .get_sandbox(&binding.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let workspace = f
        .store
        .get_workspace(&binding.workspace_id)
        .await
        .unwrap()
        .unwrap();
    let at = crate::now_rfc3339();
    let now = crate::seconds_from_rfc3339(&at).unwrap() as i64;
    sandbox.status = SandboxStatus::Retired;
    sandbox.retired_at = Some("2026-01-01T00:00:00Z".into());
    let mut home = SandboxHome::reserve(
        &sandbox.id,
        layer3_adapter::HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "storage".into(),
            capacity_gib: 64,
            template_name: "seed".into(),
            template_generation: "original".into(),
        },
    )
    .unwrap();
    home.released = true;
    sandbox.lifecycle.home = Some(Box::new(home));
    let mut intent = BindingPreparationIntent {
        version: 1,
        admission_id: "admitted-event".into(),
        target_id: "recipient".into(),
        request_hash: "a".repeat(64),
        binding_id: binding.binding_id.clone(),
        owner: binding.owner.clone(),
        manager: binding.manager.clone(),
        generation: binding.generation,
        binding_revision: binding.revision,
        binding_digest: content_digest(&binding).unwrap(),
        sandbox_digest: content_digest(&sandbox).unwrap(),
        workspace_digest: content_digest(&workspace).unwrap(),
        admitted_at: now - 1,
        expires_at: now + 600,
    };
    let reserve = |intent: &BindingPreparationIntent| {
        binding.prepare_retired_hierarchy(intent, &sandbox, &workspace, &f.key, at.clone())
    };
    let first = reserve(&intent).unwrap();
    assert_eq!(reserve(&intent).unwrap(), first);
    assert_ne!(first.reserved.sandbox_id, sandbox.id);
    assert_ne!(first.reserved.workspace_id, workspace.id);
    assert_eq!(first.reserved.profile, binding.profile);

    intent.admission_id = "another-event".into();
    let other = reserve(&intent).unwrap();
    assert_ne!(other.reserved.sandbox_id, first.reserved.sandbox_id);
    assert_ne!(other.reserved.workspace_id, first.reserved.workspace_id);
    intent.binding_revision -= 1;
    assert!(reserve(&intent).is_err());
}
