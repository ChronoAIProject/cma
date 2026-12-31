use super::*;
use cma_core_store::guarded::TransitionOutcome;

async fn admitted(store: &MongoSandboxStore) -> OperationContext {
    let parent = crate::store::sandbox_mongo_integration_tests::workspace_admission_tests::admit_provisioning_sandbox(
        store,
        provisioning_sandbox(Kind::Sandbox.id()),
    )
    .await;
    let admitted = Kind::Sandbox
        .sandbox_operation(store)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(admitted.lease.op_fence, 1);
    assert_eq!(parent.operation_lease(), Some(&admitted.lease));
    Kind::Sandbox.expire(store).await;
    assert_eq!(
        Kind::Sandbox
            .claim(store, "original", at(0), at(5))
            .await
            .unwrap(),
        Some(2)
    );
    let claimed = Kind::Sandbox
        .sandbox_operation(store)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        store
            .core()
            .begin_cold_create_allocation(&claimed)
            .await
            .unwrap(),
        TransitionOutcome::Applied
    );
    claimed
}

async fn renew(
    store: &MongoSandboxStore,
    ctx: &OperationContext,
) -> Result<Confirmed<ActiveOpLease>, SandboxStoreError> {
    let phases = store.sandbox_phases("provisioning");
    phases
        .renew_operation_lease(ctx, phases.server_time_ms().await?)
        .await
}

async fn publish(
    store: &MongoSandboxStore,
    ctx: &OperationContext,
    before: &Sandbox,
) -> Result<TransitionOutcome, SandboxStoreError> {
    let mut next = before.clone();
    next.name = "authorized-publication".into();
    next.revision += 1;
    store
        .core()
        .save_cold_create_progress(
            ctx,
            before.revision,
            &next,
            crate::store::sandbox_replacement_fields,
        )
        .await
}

async fn snapshot(store: &MongoSandboxStore, ctx: &OperationContext) -> Sandbox {
    store.get_sandbox(&ctx.sandbox_id).await.unwrap().unwrap()
}

pub(super) async fn malformed_claim() {
    let (client, name) = database("numbered_scalar_identity").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let independent = peer(&name).await;
    let ctx = admitted(&store).await;
    let snapshot = snapshot(&store, &ctx).await;
    let original = Kind::Sandbox.row(&independent).await;
    for fields in [
        doc! {"op_lease.owner_member": ["original"]},
        doc! {"op_lease.op_fence": [2_i64]},
        doc! {"op_lease.op_fence": 2.0_f64},
        doc! {"op_lease.op_id": [Bson::Null]},
    ] {
        Kind::Sandbox.set(&independent, fields).await;
        let malformed = Kind::Sandbox.row(&independent).await;
        assert!(!matches!(
            renew(&store, &ctx).await,
            Ok(Confirmed::Applied(_) | Confirmed::Replayed(_))
        ));
        assert!(!matches!(
            publish(&store, &ctx, &snapshot).await,
            Ok(TransitionOutcome::Applied)
        ));
        assert_eq!(Kind::Sandbox.row(&independent).await, malformed);
        Kind::Sandbox
            .rows(&independent)
            .replace_one(doc! {"_id":Kind::Sandbox.id()}, original.clone())
            .await
            .unwrap();
    }
    assert_eq!(
        publish(&store, &ctx, &snapshot).await.unwrap(),
        TransitionOutcome::Applied
    );
    client.database(&name).drop().await.unwrap();
}

pub(super) async fn publication_expiry() {
    let (client, name) = database("numbered_publication_expiry").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let independent = peer(&name).await;
    let ctx = admitted(&store).await;
    let old = snapshot(&store, &ctx).await;
    tokio::time::sleep(Duration::from_millis(25)).await;
    let renewed = match renew(&independent, &ctx).await.unwrap() {
        Confirmed::Applied(lease) | Confirmed::Replayed(lease) => lease,
        other => panic!("expected live incumbent renewal, got {other:?}"),
    };
    assert!(renewed.lease_until_ms > ctx.lease.lease_until_ms);
    assert_eq!(renewed.op_fence, ctx.lease.op_fence);
    assert_eq!(
        publish(&store, &ctx, &old).await.unwrap(),
        TransitionOutcome::Applied
    );
    let after = Kind::Sandbox
        .sandbox_operation(&independent)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after.lease, renewed);
    let current = snapshot(&store, &after).await;
    assert_eq!(current.name, "authorized-publication");
    assert_eq!(current.revision, old.revision + 1);
    Kind::Sandbox.expire(&independent).await;
    let before = Kind::Sandbox.row(&independent).await;
    assert_eq!(
        publish(&store, &after, &current).await.unwrap(),
        TransitionOutcome::Superseded
    );
    assert_eq!(Kind::Sandbox.row(&independent).await, before);
    client.database(&name).drop().await.unwrap();
}

pub(super) async fn takeover() {
    let (client, name) = database("numbered_publication_takeover").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let independent = peer(&name).await;
    let predecessor = admitted(&store).await;
    Kind::Sandbox.expire(&independent).await;
    assert_eq!(
        Kind::Sandbox
            .claim(&independent, "successor", at(0), at(15))
            .await
            .unwrap(),
        Some(3)
    );
    let successor = Kind::Sandbox
        .sandbox_operation(&independent)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(successor.lease.op_id, predecessor.lease.op_id);
    assert_eq!(
        successor.lease.originating_fence(),
        predecessor.lease.originating_fence()
    );
    assert_eq!(successor.owner_epoch, predecessor.owner_epoch + 1);
    let snapshot = snapshot(&independent, &successor).await;
    let before = Kind::Sandbox.row(&independent).await;
    assert_eq!(
        renew(&store, &predecessor).await.unwrap(),
        Confirmed::StaleFence
    );
    assert_eq!(
        publish(&store, &predecessor, &snapshot).await.unwrap(),
        TransitionOutcome::StaleFence
    );
    assert_eq!(Kind::Sandbox.row(&independent).await, before);
    assert_eq!(
        publish(&independent, &successor, &snapshot).await.unwrap(),
        TransitionOutcome::Applied
    );
    let after = independent
        .get_sandbox(&successor.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after.revision, snapshot.revision + 1);
    assert_eq!(after.name, "authorized-publication");
    assert_eq!(after.operation_lease(), Some(&successor.lease));
    client.database(&name).drop().await.unwrap();
}

pub(super) async fn protected_completion() {
    use crate::sandbox::worker::native_create::ColdCreateReceipt;
    use crate::sandbox::ManagedSandboxCredentials;
    use layer2_core::sandbox::{
        binding::ProvidedCredential, RuntimeBinding, SandboxCredentialSource,
    };
    use layer3_adapter::wire::v4::{
        BootstrapRuntimeReceipt, BootstrapRuntimeResponse, PublishedWorkspace,
    };

    let (client, name) = database("work_protected_completion").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let custody = store.create_credential_custody_fixture().await;
    let mut parent = provisioning_sandbox(Kind::Sandbox.id());
    let supplied = ProvidedCredential::new("nyx_fixture_supplied_0000000000000001".into()).unwrap();
    parent.credential.source = SandboxCredentialSource::Provided {
        key_sha256: supplied.sha256(),
    };
    let material =
        ManagedSandboxCredentials::provided_material(&parent.id, &parent.owner, &[], &supplied)
            .unwrap();
    let credential = material.authority.clone();
    custody.insert(material).await.unwrap();
    let parent = crate::store::sandbox_mongo_integration_tests::workspace_admission_tests::admit_provisioning_sandbox(&store, parent).await;
    let ctx = Kind::Sandbox
        .sandbox_operation(&store)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(parent.operation_lease(), Some(&ctx.lease));
    assert_eq!(
        store
            .core()
            .begin_cold_create_allocation(&ctx)
            .await
            .unwrap(),
        TransitionOutcome::Applied
    );
    let mut bound = store.read_executing_create(&ctx).await.unwrap().unwrap();
    let home =
        crate::store::sandbox_mongo_integration_tests::native_home_fixture::native_home(&bound.id);
    let runtime_version = home
        .native_pool
        .as_ref()
        .unwrap()
        .request
        .pool
        .spec
        .image
        .uri
        .clone();
    bound.lifecycle.home = Some(Box::new(home));
    bound.lifecycle.runtime_generation_high_water = ctx.runtime_generation;
    bound.runtime = Some(RuntimeBinding {
        runtime_id: "agent-sandbox:member:sandbox-uid".into(),
        runtime_version,
        boot_id: Some("a".repeat(32)),
        provision_generation: Some(ctx.runtime_generation),
        bound_at: at(0),
    });
    let previous_revision = bound.revision;
    bound.revision += 1;
    assert_eq!(
        store
            .core()
            .save_cold_create_progress(
                &ctx,
                previous_revision,
                &bound,
                crate::store::sandbox_replacement_fields
            )
            .await
            .unwrap(),
        TransitionOutcome::Applied
    );
    let (parent, workspace_id, profile) = store
        .read_cold_create_workspace(&ctx)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(parent, bound);
    let completed_at = at(0);
    let workspace_name = profile.content.workspace_name().unwrap();
    let bootstrap = BootstrapRuntimeResponse::new(
        ctx.lease.op_fence,
        BootstrapRuntimeReceipt {
            rt_op_id: ctx.keys().supervisor_operation_key("bootstrap").to_string(),
            default_workspace: PublishedWorkspace {
                workspace_id: workspace_id.to_string(),
                name: workspace_name.clone(),
                path: format!("/home/cma/{workspace_name}"),
                resolved_commit: "b".repeat(40),
                source_commit: None,
            },
            install_commands: Vec::new(),
        },
    );
    let revisions = store.read_pinned_agent_revisions(&profile).await.unwrap();
    let make_receipt = |bootstrap: BootstrapRuntimeResponse| {
        let mut receipt = ColdCreateReceipt::for_publication_fixture(
            parent.clone(),
            credential.clone(),
            bootstrap,
            workspace_id.clone(),
            profile.clone(),
        );
        receipt.pinned_agents = Some(crate::sandbox::worker::native_create::PinnedAgents {
            capabilities: layer2_core::RuntimeCapabilities::new([
                layer2_core::RuntimeCapability::Conversation,
            ]),
            revisions: revisions.clone(),
        });
        receipt
    };
    let mut expected = parent.clone();
    expected.credential.current = Some(credential.clone());
    expected.credential.delivered = true;
    expected.credential.key_generation = 1;
    expected.work.settle(completed_at.clone());
    expected
        .transition(SandboxStatus::Active, completed_at.clone(), None)
        .unwrap();
    // Each bootstrap slot admits an Agent in the same publication transaction.
    for _ in &revisions {
        expected.revision += 1;
        expected.last_activity_at.clone_from(&completed_at);
    }
    let prefix = store.sandbox_events(&parent.id, 0, 10).await.unwrap();
    assert_eq!(prefix.len(), 1);
    assert_eq!(prefix[0].kind, SandboxEventKind::Created);
    assert_eq!(
        store
            .commit_cold_create(
                &ctx,
                &custody,
                make_receipt(bootstrap.clone()),
                &completed_at
            )
            .await
            .unwrap(),
        Confirmed::Applied(())
    );
    let independent = peer(&name).await;
    assert_eq!(
        independent.get_sandbox(&parent.id).await.unwrap(),
        Some(expected.clone())
    );
    assert!(Kind::Sandbox
        .sandbox_operation(&independent)
        .await
        .unwrap()
        .is_none());
    let terminal = Kind::Sandbox.row(&independent).await;
    let witness = terminal.get_document("op_terminal_result").unwrap();
    assert_eq!(
        witness.get_i64("op_fence").unwrap(),
        i64::try_from(ctx.lease.op_fence).unwrap()
    );
    assert_eq!(
        terminal.get_document("op_lease").unwrap(),
        &mongodb::bson::serialize_to_document(&ctx.lease).unwrap()
    );
    let ready = independent
        .get_workspace(&workspace_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ready.status, WorkspaceStatus::Ready);
    assert_eq!(ready.profile, profile);
    assert_eq!(ready.sandbox_id, parent.id);
    assert_eq!(
        ready.resolved_commit.as_deref(),
        Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")
    );
    assert_eq!(
        independent
            .commit_cold_create(
                &ctx,
                &custody,
                make_receipt(bootstrap.clone()),
                &completed_at
            )
            .await
            .unwrap(),
        Confirmed::Replayed(())
    );
    assert!(matches!(
        renew(&independent, &ctx).await.unwrap(),
        Confirmed::Superseded | Confirmed::StaleFence
    ));
    assert_eq!(Kind::Sandbox.row(&independent).await, terminal);
    assert_eq!(
        independent.get_workspace(&workspace_id).await.unwrap(),
        Some(ready.clone())
    );
    let events = independent.sandbox_events(&parent.id, 0, 10).await.unwrap();
    assert_eq!(&events[..prefix.len()], prefix.as_slice());
    assert_eq!(events.len(), prefix.len() + 3 + 2 * revisions.len());
    assert_eq!(
        events[1].kind,
        SandboxEventKind::WorkspaceCreated {
            workspace_id: workspace_id.clone()
        }
    );
    assert_eq!(
        events[2].kind,
        SandboxEventKind::WorkspaceReady {
            workspace_id: workspace_id.clone(),
            resolved_commit: "b".repeat(40)
        }
    );
    assert_eq!(
        events[3].kind,
        SandboxEventKind::StatusChanged {
            from: SandboxStatus::Provisioning,
            to: SandboxStatus::Active
        }
    );
    for pair in events[4..].chunks_exact(2) {
        let SandboxEventKind::WorktreeCreated {
            workspace_id: workspace,
            worktree_id,
        } = &pair[0].kind
        else {
            panic!("expected the pinned Agent's Worktree");
        };
        assert_eq!(workspace, &workspace_id);
        assert!(matches!(
            &pair[1].kind,
            SandboxEventKind::AgentCreated { workspace_id: parent, worktree_id: tree, .. }
                if parent == workspace && tree == worktree_id
        ));
    }
    let mut changed = bootstrap;
    changed.receipt.default_workspace.resolved_commit = "c".repeat(40);
    assert_eq!(
        independent
            .commit_cold_create(&ctx, &custody, make_receipt(changed), &completed_at)
            .await
            .unwrap(),
        Confirmed::Superseded
    );
    assert_eq!(Kind::Sandbox.row(&independent).await, terminal);
    assert_eq!(
        independent.get_sandbox(&parent.id).await.unwrap(),
        Some(expected)
    );
    assert_eq!(
        independent.get_workspace(&workspace_id).await.unwrap(),
        Some(ready)
    );
    assert_eq!(
        independent.sandbox_events(&parent.id, 0, 10).await.unwrap(),
        events
    );
    client.database(&name).drop().await.unwrap();
}
