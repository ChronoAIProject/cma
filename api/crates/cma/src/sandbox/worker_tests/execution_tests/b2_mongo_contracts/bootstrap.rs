use super::*;
use crate::sandbox::worker_tests::native_pool_tests::NATIVE_POOL_FIXTURE_IMAGE;
use layer2_core::sandbox::binding::{
    map_profile, BindingAdmissionFence, BindingWork, ProvidedCredential, ProviderBinding,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::sandbox::worker_tests::execution_tests) enum Source {
    Managed,
    Provided,
    Binding,
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn cold_native_receiver_requires_the_original_recorded_allocation() {
    use cma_am_mongo_primitives::guarded::TransitionOutcome;
    use mongodb::bson::Bson;

    let (store, database) = create_store().await;
    let harness = Harness::new(Vec::new(), 0, Duration::ZERO).await;
    let mut sandbox = harness.create().await;
    let native = store.claimed_prepared_create_fixture(sandbox.clone()).await;
    sandbox.id = native.id;
    let ctx = admit(&store, sandbox, &layer2_core::now_rfc3339()).await;
    let read_current = || store.read_executing_cold_create_receiver(&ctx);
    assert!(read_current().await.unwrap().is_none());
    assert_eq!(
        store.begin_cold_create_allocation(&ctx).await.unwrap(),
        TransitionOutcome::Applied
    );
    assert!(read_current().await.unwrap().is_none());

    let mut bound = store.read_executing_create(&ctx).await.unwrap().unwrap();
    let revision = bound.revision;
    bound.runtime = native.runtime;
    bound.lifecycle.home = native.lifecycle.home;
    bound.lifecycle.runtime_generation_high_water = ctx.runtime_generation;
    bound.revision += 1;
    assert_eq!(
        store
            .save_cold_create_progress(&ctx, revision, &bound)
            .await
            .unwrap(),
        TransitionOutcome::Applied
    );
    let reopened = MongoSandboxStore::open(database.client(), database.name())
        .await
        .unwrap();
    let observed = reopened
        .read_executing_cold_create_receiver(&ctx)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(observed.runtime, bound.runtime);
    assert_eq!(observed.lifecycle.home, bound.lifecycle.home);

    let mut stale = ctx.clone();
    stale.lease.op_fence += 1;
    assert!(store
        .read_executing_cold_create_receiver(&stale)
        .await
        .unwrap()
        .is_none());

    let rows = database.collection::<Document>("sandboxes");
    let filter = doc! {"_id": ctx.sandbox_id.as_str()};
    let row = rows.find_one(filter.clone()).await.unwrap().unwrap();
    let original = row.get_document("op_create_allocation_dispatch").unwrap();
    for (field, value) in [
        ("allocation_id", Bson::from("foreign-allocation")),
        ("op_id", Bson::from("foreign-operation")),
        ("origin_fence", Bson::Int64(2)),
        ("runtime_generation", Bson::Int64(2)),
    ] {
        let mut changed = original.clone();
        changed.insert(field, value);
        assert_eq!(
            rows.update_one(
                filter.clone(),
                doc! {"$set": {"op_create_allocation_dispatch": changed}},
            )
            .await
            .unwrap()
            .matched_count,
            1
        );
        assert!(read_current().await.unwrap().is_none(), "{field}");
    }
    assert_eq!(
        rows.update_one(
            filter.clone(),
            doc! {"$unset": {"op_create_allocation_dispatch": ""}},
        )
        .await
        .unwrap()
        .matched_count,
        1
    );
    assert!(read_current().await.unwrap().is_none());
    assert_eq!(
        rows.update_one(
            filter,
            doc! {"$set": {
                "op_create_allocation_dispatch": original.clone(),
                "record.lifecycle.home.native_pool.claim.uid": "foreign-claim",
            }},
        )
        .await
        .unwrap()
        .matched_count,
        1
    );
    assert!(read_current().await.unwrap().is_none());
    database.drop().await.unwrap();
}

pub(super) async fn exercise_bootstrap_replay(source: Source) {
    exercise_bootstrap_with_policy(source, false).await
}

pub(in crate::sandbox::worker_tests::execution_tests) async fn exercise_bootstrap_policy_replay(
    source: Source,
) {
    exercise_bootstrap_with_policy(source, true).await
}

async fn exercise_bootstrap_with_policy(source: Source, verify_policy: bool) {
    use crate::sandbox::credential::tests::RoutedCredentialProvider;
    use layer2_core::sandbox::SandboxCredentialSource;

    let (store, database) = create_store().await;
    let custody = Arc::new(store.create_credential_custody_fixture().await);
    let harness = Harness::new(vec!["true".into()], 0, Duration::ZERO).await;
    let mut sandbox = harness.create().await;
    let key = fixture_key();
    let at = layer2_core::now_rfc3339();
    let provider = RoutedCredentialProvider::new(custody.clone()).await;
    let credentials = Some(provider.controller.as_ref());
    let binding = if source == Source::Binding {
        Some(stage_binding(&database, &*custody, &mut sandbox, &at).await)
    } else {
        None
    };
    if source == Source::Provided {
        sandbox.credential.source = SandboxCredentialSource::Provided {
            key_sha256: key.sha256(),
        };
        let material =
            ManagedSandboxCredentials::provided_material(&sandbox.id, &sandbox.owner, &[], &key)
                .unwrap();
        custody.insert(material).await.unwrap();
    }
    sandbox.work.execution = Some(custom_execution());
    let admitted = admit_with_binding(&store, sandbox, &at, binding.as_ref()).await;
    let ctx = &admitted;
    store.begin_cold_create_allocation(ctx).await.unwrap();
    let mut parent = store.read_executing_create(ctx).await.unwrap().unwrap();
    let home = fixture_home(&ctx.sandbox_id);
    let attachment = home.attachment().unwrap();
    parent.lifecycle.home = Some(Box::new(home));
    let make_adapter = || {
        Arc::new(
            CodexAdapter::with_backend(harness.backend.clone(), CodexSandboxSpec::default())
                .with_home_volumes(Arc::new(InstallationHome(attachment.clone()))),
        ) as Arc<dyn SandboxAdapter>
    };
    let adapter = make_adapter();
    let worker = |member: &str, adapter, execution| {
        if !verify_policy {
            return harness.worker_with_adapter(member, adapter);
        }
        SandboxWorker::new(
            harness.worker_dependencies(
                Arc::new(store.clone()),
                adapter,
                harness.credentials.clone(),
            ),
            SandboxWorkerConfig::new(
                member,
                "test",
                NATIVE_POOL_FIXTURE_IMAGE,
                harness.policy.clone(),
            )
            .with_execution(execution),
        )
    };
    let original = worker("original", adapter.clone(), custom_execution());
    // This fixture's fresh backend assigns runtime-1 to its first allocation.
    let runtime = RuntimeHandle::new("runtime-1");
    let before = parent.revision;
    parent.revision += 1;
    store
        .save_cold_create_progress(ctx, before, &parent)
        .await
        .unwrap();
    let bootstrap_key = layer2_core::DeterministicKeyTree::new(
        ctx.sandbox_id.as_str(),
        &ctx.lease.op_id,
        ctx.lease.originating_fence(),
    )
    .supervisor_operation_key("bootstrap");
    harness.backend.record_credential_requests();
    harness
        .backend
        .lose_next_lifecycle_response(&runtime, bootstrap_key.as_str());
    assert!(matches!(
        original
            .execute_cold_create_in_fixture_scope(&store, credentials, &custody, ctx)
            .await,
        Err(PhaseBError::RetryAfter(_))
    ));
    let bound = store.read_executing_create(ctx).await.unwrap().unwrap();
    assert_eq!(bound.runtime.as_ref().unwrap().runtime_id, runtime.0);
    if verify_policy {
        assert_eq!(bound.status, SandboxStatus::Provisioning);
        assert_eq!(bound.work.execution, Some(custom_execution()));
    }
    let inventory = adapter.runtime_inventory().await.unwrap();
    assert_eq!(inventory.len(), 1);
    assert_eq!(inventory[0].handle, runtime);
    drop(original);
    assert_eq!(
        database
            .collection::<Document>("sandboxes")
            .update_one(
                doc! {"_id": ctx.sandbox_id.as_str()},
                doc! {"$set": {"op_lease.lease_until_ms": mongodb::bson::DateTime::now().timestamp_millis() - 1}},
            )
            .await
            .unwrap()
            .matched_count,
        1
    );
    let previous = store
        .read_admitted_sandbox_operation(
            &ctx.sandbox_id,
            layer2_core::sandbox_shard_id(ctx.sandbox_id.as_str()),
        )
        .await
        .unwrap()
        .unwrap();
    let Confirmed::Applied(ctx) = store
        .sandbox_phases("provisioning")
        .claim_expired_operation(&previous, "replacement", previous.owner_epoch + 1)
        .await
        .unwrap()
    else {
        panic!("replacement did not claim the expired Create");
    };
    assert_eq!(ctx.lease.op_id, admitted.lease.op_id);
    assert_eq!(ctx.lease.originating_fence(), admitted.lease.op_fence);
    assert!(ctx.lease.op_fence > admitted.lease.op_fence);
    let replacement = worker(
        "replacement",
        make_adapter(),
        ProvisioningExecution::default(),
    );
    let receipt = replacement
        .execute_cold_create_in_fixture_scope(&store, credentials, &custody, &ctx)
        .await
        .unwrap();
    assert_eq!(receipt.parent.runtime, bound.runtime);
    let inventory = adapter.runtime_inventory().await.unwrap();
    assert_eq!(inventory.len(), 1);
    assert_eq!(inventory[0].handle, runtime);
    let requests = harness.backend.bootstrap_requests();
    let [(first_runtime, first), (replay_runtime, replay)] = requests.as_slice() else {
        panic!("expected one Bootstrap and one replay");
    };
    assert_eq!(first_runtime, &runtime);
    assert_eq!(replay_runtime, &runtime);
    assert_eq!(first.authority_fence, admitted.lease.op_fence);
    assert_eq!(replay.authority_fence, ctx.lease.op_fence);
    assert_eq!(first.request, replay.request);
    assert_eq!(first.provenance, replay.provenance);
    assert_eq!(
        replay.provenance.as_ref().unwrap().originating_fence,
        admitted.lease.op_fence
    );
    assert_eq!(first.request.rt_op_id, bootstrap_key.as_str());
    assert_eq!(replay.request.rt_op_id, bootstrap_key.as_str());
    assert_eq!(receipt.bootstrap.receipt.rt_op_id, bootstrap_key.as_str());
    assert_eq!(receipt.bootstrap.authority_fence, ctx.lease.op_fence);
    if source != Source::Managed {
        assert_eq!(
            requests[1].1.request.credential.value.expose(),
            key.expose()
        );
    }
    if let Some(binding) = &binding {
        let plan = &requests[1].1.request.default_workspace;
        assert_eq!(plan.workspace_id, binding.workspace_id.as_str());
        assert_eq!(plan.name, "binding-project");
    }
    assert_eq!(requests[1].1.request.install.timeout_seconds, 20);
    assert_eq!(requests[1].1.request.install.total_timeout_seconds, 30);
    assert_eq!(requests[1].1.request.default_workspace.clone_depth, 2);
    let retained = replacement
        .execute_cold_create_in_fixture_scope(&store, credentials, &custody, &ctx)
        .await
        .unwrap();
    assert_eq!(retained.bootstrap, receipt.bootstrap);
    assert_eq!(
        store
            .commit_cold_create(&ctx, &custody, receipt, &at)
            .await
            .unwrap(),
        Confirmed::Applied(())
    );
    let later = layer2_core::rfc3339_at(SystemTime::now() + Duration::from_secs(2));
    let reopened = MongoSandboxStore::open(database.client(), database.name())
        .await
        .unwrap();
    let events = reopened
        .sandbox_events(&ctx.sandbox_id, 0, 20)
        .await
        .unwrap();
    crate::sandbox::worker_tests::base_creation::assert_cold_workspace_publication_order(
        &events,
        &replay.request.default_workspace.workspace_id,
    );
    assert_eq!(
        reopened
            .commit_cold_create(&ctx, &custody, retained, &later)
            .await
            .unwrap(),
        Confirmed::Replayed(())
    );
    assert_eq!(
        reopened
            .sandbox_events(&ctx.sandbox_id, 0, 20)
            .await
            .unwrap(),
        events
    );

    let row = database
        .collection::<Document>("sandboxes")
        .find_one(doc! {"_id": ctx.sandbox_id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_str("status").unwrap(), "active");
    if verify_policy {
        assert_cold_policy_cannot_be_erased(&reopened, &ctx.sandbox_id, &later).await;
    }
    if let Some(binding) = &binding {
        use layer2_core::sandbox::store::{SandboxStore, WorkspaceStore};
        let workspace = store
            .get_workspace(&binding.workspace_id)
            .await
            .unwrap()
            .unwrap();
        let environment = binding.profile.environment.as_ref().unwrap();
        assert_eq!(workspace.profile.content, environment.workspace);
        assert_eq!(workspace.sandbox_id, binding.sandbox_id);
        let parent = store
            .get_sandbox(&binding.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(parent.credential.source, binding.credential_source());
        assert_eq!(
            parent.credential.current,
            Some(
                custody
                    .get(&binding.sandbox_id, 1)
                    .await
                    .unwrap()
                    .unwrap()
                    .authority
            ),
        );
    }
    assert_eq!(
        database
            .collection::<Document>("workspaces")
            .count_documents(doc! {"sandbox_id": ctx.sandbox_id.as_str(), "status": "ready"})
            .await
            .unwrap(),
        1
    );
    let debts =
        database.collection::<Document>(cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS);
    if source == Source::Managed {
        assert_eq!(provider.mint_requests().len(), 1);
        assert_eq!(
            debts
                .count_documents(doc! {"sandbox_id": ctx.sandbox_id.as_str(), "status": "settled"})
                .await
                .unwrap(),
            1
        );
    } else {
        assert!(provider.mint_requests().is_empty());
        assert_eq!(
            debts
                .count_documents(doc! {"sandbox_id": ctx.sandbox_id.as_str()})
                .await
                .unwrap(),
            0
        );
    }
    assert!(harness.actions.snapshot().is_empty());
    database.drop().await.unwrap();
}

fn fixture_key() -> ProvidedCredential {
    ProvidedCredential::new("nyx_fixture_supplied_0000000000000001".into()).unwrap()
}

pub(super) async fn stage_binding(
    database: &mongodb::Database,
    custody: &impl SandboxCredentialCustody,
    sandbox: &mut Sandbox,
    at: &str,
) -> ProviderBinding {
    let key = fixture_key();
    let provider = layer2_core::profiles::AgentProvider::default();
    let profile = serde_json::json!({
        "schema_version": 1,
        "metadata": {"name": "b2-binding", "owner": {"kind": "human", "subject": sandbox.owner.as_str()}, "provider": "registered"},
        "model": {"access": "managed", "service": provider.connection_services().managed,
            "api_type": "supported", "model": "fixture-model", "thinking_effort": "medium"},
        "permission": {"action_mode": "guarded"}, "context": {},
        "environment": {"size": {"cpu_cores": 1, "memory_gib": 2},
            "workspace": {"type": "directory", "name": "binding-project"}}
    });
    let digest = format!(
        "sha256:{}",
        layer2_core::profiles::content_digest(&profile).unwrap()
    );
    let plan = map_profile(
        profile,
        &digest,
        provider,
        "supported",
        ProfileCapacityBounds {
            min_cpu_millis: 100,
            max_cpu_millis: 8_000,
            min_memory_mib: 128,
            max_memory_mib: 16_384,
        },
    )
    .unwrap();
    let mut binding = ProviderBinding::new(
        "b2-binding".into(),
        SubjectId::new("fixture-manager"),
        plan,
        key.sha256(),
        at.into(),
    )
    .unwrap();
    binding.work = BindingWork::ProvisionSandbox;
    binding.advance_revision(at.into()).unwrap();
    // Start from an already configured Binding. Sandbox admission still has
    // to fence this record and reserve its Workspace using the production writer.
    database
        .collection::<Document>("provider_bindings")
        .insert_one(doc! {
            "_id": &binding.binding_id, "document_schema_version": 1_i64,
            "revision": i64::try_from(binding.revision).unwrap(),
            "generation": i64::try_from(binding.generation).unwrap(), "pending": true,
            "record": mongodb::bson::serialize_to_document(&binding).unwrap(),
        })
        .await
        .unwrap();
    sandbox.id = binding.sandbox_id.clone();
    sandbox.owner = binding.owner.clone();
    sandbox.profile.content = binding
        .profile
        .environment
        .as_ref()
        .unwrap()
        .sandbox
        .clone();
    sandbox.profile.digest =
        layer2_core::profiles::content_digest(&sandbox.profile.content).unwrap();
    sandbox.credential.source = binding.credential_source();
    sandbox.credential.reaches = sandbox.profile.content.service_scopes.clone();
    custody
        .insert(ManagedSandboxCredentials::binding_material(&binding, &key).unwrap())
        .await
        .unwrap();
    binding
}

pub(super) async fn admit_with_binding(
    store: &MongoSandboxStore,
    sandbox: Sandbox,
    at: &str,
    binding: Option<&ProviderBinding>,
) -> OperationContext {
    let Some(binding) = binding else {
        return admit(store, sandbox, at).await;
    };
    let id = sandbox.id.clone();
    let name = SandboxAdmissionName::Exact(sandbox.name.clone());
    let mut request = SandboxAdmission::new(sandbox, name, 1, at.into()).unwrap();
    request.binding = Some(BindingAdmissionFence::environment(binding));
    store.admit_sandbox(request).await.unwrap();
    store
        .read_admitted_sandbox_operation(&id, layer2_core::sandbox_shard_id(id.as_str()))
        .await
        .unwrap()
        .unwrap()
}
