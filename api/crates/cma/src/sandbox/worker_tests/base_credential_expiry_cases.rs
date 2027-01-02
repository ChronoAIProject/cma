async fn assert_expiring_create_rolls_back(hold_claim: bool) {
    use crate::sandbox::credential::SandboxCredentialCustody;
    use crate::sandbox::worker::credential_rotation::CredentialIssuanceFence;
    use crate::sandbox::worker::fenced_timeout::{
        FencedTimeoutGuard, Outcome, PhaseBError, QuiescenceProof,
    };
    use crate::sandbox::worker::native_create::ColdWorkspaceSeed;
    use crate::sandbox::{CredentialIssuance, IssuanceIdentity, IssuanceState};
    use cma_core_store::guarded::TransitionOutcome;
    use layer2_core::sandbox::{lifecycle::OpExecPhase, RuntimeBinding, SandboxHome};
    use layer3_adapter::{HomeVolumeReceipt, HomeVolumeScope};

    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let (database, store) = open_numbered_create_fixture().await;
    use layer3_adapter::hosted::RuntimeRoutingStore as _;
    let routing = crate::store::runtime_routing::MongoRuntimeRouting::open(&database, "test", true)
        .await
        .unwrap();
    let ctx = admit_numbered_create(&store, harness.create().await).await;
    let id = ctx.sandbox_id.clone();
    let route_rows = database.collection::<mongodb::bson::Document>("runtime_backend_routes");
    let sandbox_rows = database.collection::<mongodb::bson::Document>("sandboxes");
    let filter = doc! { "_id": id.as_str() };
    let before = sandbox_rows
        .find_one(filter.clone())
        .await
        .unwrap()
        .unwrap();
    let route_count = route_rows.count_documents(doc! {}).await.unwrap();
    assert_eq!(
        routing
            .preview(id.as_str(), ctx.runtime_generation, true)
            .await
            .unwrap(),
        Some(true),
    );
    assert_eq!(
        route_rows.count_documents(doc! {}).await.unwrap(),
        route_count
    );
    assert_eq!(
        sandbox_rows.find_one(filter).await.unwrap().unwrap(),
        before
    );
    let at = layer2_core::now_rfc3339();
    assert_eq!(
        store
            .core()
            .begin_journaled_cold_create_allocation(&ctx)
            .await
            .unwrap(),
        TransitionOutcome::Applied,
    );
    let mut parent = store.read_executing_create(&ctx).await.unwrap().unwrap();
    let mut policy = home_tests::home_policy();
    let scope_kind = if hold_claim {
        policy.mode = layer3_adapter::HomeVolumeMode::NativeVctEmptyV1;
        policy.template_name.clear();
        policy.template_generation.clear();
        "native-vct-empty-v1"
    } else {
        "kubernetes-pvc-v1"
    };
    let mut home = SandboxHome::reserve(&id, policy).unwrap();
    home.request.scope = Some(
        HomeVolumeScope::from_authority(scope_kind, &["fixture", "cma-test", "test"]).unwrap(),
    );
    if !hold_claim {
        home.bind(HomeVolumeReceipt {
            volume_id: home.request.volume_id.clone(),
            request_sha256: home.request.computed_sha256(),
            storage_reference: "fixture-home".into(),
            storage_generation: "fixture-generation".into(),
            native_authority: None,
        })
        .unwrap();
    }
    let attachment = home.attachment();
    parent.lifecycle.home = Some(Box::new(home));
    let revision = parent.revision;
    parent.revision += 1;
    assert_eq!(
        store
            .core()
            .save_cold_create_progress(
                &ctx,
                revision,
                &parent,
                crate::store::sandbox_replacement_fields
            )
            .await
            .unwrap(),
        TransitionOutcome::Applied,
    );
    let provider = expiry_provider::Provider::new(&store, &ctx, &parent, attachment).await;
    let claim_request = if hold_claim {
        let home = parent.lifecycle.home.as_mut().unwrap();
        let request = provider
            .native_claim_request(&home.request, ctx.runtime_generation)
            .await;
        home.native_pool = Some(Box::new(layer2_core::sandbox::SandboxNativePool {
            request: request.clone(),
            claim: None,
            cleanup: None,
            cleaned: false,
        }));
        Some(request)
    } else {
        None
    };
    if !hold_claim {
        parent.runtime = Some(RuntimeBinding {
            boot_id: Some("a".repeat(32)),
            runtime_id: provider.handle.0.clone(),
            runtime_version: provider.image.clone(),
            provision_generation: Some(ctx.runtime_generation),
            bound_at: at.clone(),
        });
        parent.lifecycle.runtime_generation_high_water = ctx.runtime_generation;
    }
    let revision = parent.revision;
    parent.revision += 1;
    assert_eq!(
        store
            .core()
            .save_cold_create_progress(
                &ctx,
                revision,
                &parent,
                crate::store::sandbox_replacement_fields
            )
            .await
            .unwrap(),
        TransitionOutcome::Applied,
    );
    harness.credentials.expire_after(CREDENTIAL_EXPIRY_MARGIN);
    let mut material = harness
        .credentials
        .issue(&parent, 1, SystemTime::now())
        .await
        .unwrap();
    material.authority.grant_fingerprint =
        layer2_core::profiles::content_digest(&parent.credential.effective_reaches()).unwrap();
    let custody = store.create_credential_custody_fixture().await;
    let intent = CredentialIssuance {
        operation_id: ctx.keys().credential_issuance_key().to_string(),
        sandbox_id: parent.id.clone(),
        owner: parent.owner.clone(),
        generation: 1,
        identity: IssuanceIdentity::Prepared {
            provider_identity: "a".repeat(64),
            request_digest: "b".repeat(64),
        },
        owner_authority: None,
        original_holder: ctx.lease.owner_member.clone(),
        original_fence: ctx.lease.originating_fence(),
        created_at: at.clone(),
        next_check_at: at.clone(),
        state: IssuanceState::Unknown,
    };
    assert!(custody
        .reserve_issued_credential(&parent, CredentialIssuanceFence::Create(&ctx), &intent)
        .await
        .unwrap());
    custody
        .accept_issued_credential(
            &parent,
            CredentialIssuanceFence::Create(&ctx),
            &intent,
            &material,
        )
        .await
        .unwrap();
    let material = custody.get(&id, 1).await.unwrap().unwrap();
    assert!(material.authority.expires_at > material.authority.issued_at);
    assert_eq!(
        seconds_from_rfc3339(&material.authority.expires_at).unwrap()
            - seconds_from_rfc3339(&material.authority.issued_at).unwrap(),
        CREDENTIAL_EXPIRY_MARGIN.as_secs(),
    );
    let (parent, workspace, profile) = store
        .read_cold_create_workspace(&ctx)
        .await
        .unwrap()
        .unwrap();
    let workspace = ColdWorkspaceSeed {
        id: workspace,
        profile,
    }
    .plan(parent.work.execution.unwrap().clone_depth)
    .unwrap();
    let store = Arc::new(store);
    let worker = SandboxWorker::new(
        harness.worker_dependencies(
            store.clone(),
            provider.adapter.clone(),
            harness.credentials.clone(),
        ),
        SandboxWorkerConfig::new(
            &ctx.lease.owner_member,
            "test",
            provider.image.clone(),
            harness.policy.clone(),
        ),
    );
    let held_claim = if let Some(request) = claim_request {
        Some(provider.start_held_claim(&store, &ctx, request).await)
    } else {
        None
    };
    let clock = || mongodb::bson::DateTime::now().timestamp_millis();
    let outcome = FencedTimeoutGuard::new(&store.sandbox_phases("provisioning"), &clock)
        .run(
            &ctx,
            async {
                let result = if hold_claim {
                    // A pending Claim has no Home attachment or persisted runtime.
                    // Test the same credential check before reusing the R1 dispatcher.
                    SandboxWorker::check_cold_bootstrap_credential_for_test(&parent, material)
                } else {
                    worker
                        .execute_cold_bootstrap(&store, &ctx, workspace, material)
                        .await
                        .map(|_| ())
                };
                assert!(matches!(result, Err(PhaseBError::CreateCredentialExpiry)));
                result
            },
            async |fenced| {
                assert!(worker
                    .fence_create_allocation(&store, fenced)
                    .await?
                    .is_none());
                Ok(None::<QuiescenceProof>)
            },
            async |()| panic!("an expiring managed credential must not publish Create"),
            async |_, _| panic!("rollback requires conclusive allocation finality"),
        )
        .await
        .unwrap();
    assert_eq!(outcome, Outcome::AwaitingQuiescence);
    provider.assert_no_bootstrap_or_credential_delivery();
    assert_eq!(
        store.get_sandbox(&id).await.unwrap().unwrap().status,
        SandboxStatus::Provisioning,
    );

    let store = crate::store::MongoSandboxStore::open(database.client(), database.name())
        .await
        .unwrap();
    let rollback = store
        .read_admitted_sandbox_operation(&id, layer2_core::sandbox_shard_id(id.as_str()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(rollback.lease.phase, OpExecPhase::FencingRollback);
    assert_eq!(rollback.lease.op_id, ctx.lease.op_id);
    let store = Arc::new(store);
    let row = database.collection::<mongodb::bson::Document>("sandboxes");
    let filter = doc! { "_id": id.as_str() };
    assert_eq!(
        row.find_one(filter.clone())
            .await
            .unwrap()
            .unwrap()
            .get_str("op_rollback_cause")
            .unwrap(),
        "create_credential_expiry"
    );
    provider.assert_late_create_closed(&ctx, &store).await;
    let (worker, routing) = provider
        .restart_worker(&harness, &database, store.clone(), rollback)
        .await;

    // The first sweep issues the UID-fenced foreground DELETE. The next sweep
    // observes the controller gone but must still wait for its label-less Pod.
    for _ in 0..2 {
        assert_eq!(
            worker
                .run_due_in(SystemTime::now(), &routing)
                .await
                .unwrap(),
            1
        );
        assert_eq!(
            store.get_sandbox(&id).await.unwrap().unwrap().status,
            SandboxStatus::Provisioning
        );
    }
    provider.assert_surviving_pod_and_one_delete();
    provider.remove_owned_pod();
    if let Some(held_claim) = held_claim {
        assert_eq!(
            worker
                .run_due_in(SystemTime::now(), &routing)
                .await
                .unwrap(),
            1
        );
        assert_eq!(
            store.get_sandbox(&id).await.unwrap().unwrap().status,
            SandboxStatus::Provisioning
        );
        let pending = row.find_one(filter.clone()).await.unwrap().unwrap();
        assert!(!pending.contains_key("op_terminal_result"));
        let posts = pending.get_document("op_create_provider_posts").unwrap();
        assert!(posts
            .get_document("sandbox")
            .unwrap()
            .contains_key("object"));
        let claim = posts.get_document("claim").unwrap();
        assert!(!claim.contains_key("object"));
        assert!(!claim.contains_key("refused"));

        held_claim.finish().await;
        let settled = row.find_one(filter.clone()).await.unwrap().unwrap();
        assert!(settled
            .get_document("op_create_provider_posts")
            .unwrap()
            .get_document("claim")
            .unwrap()
            .get_bool("refused")
            .unwrap());
        provider.assert_one_claim_post();
    }
    assert_eq!(
        worker
            .run_due_in(SystemTime::now(), &routing)
            .await
            .unwrap(),
        1
    );
    let failed = store.get_sandbox(&id).await.unwrap().unwrap();
    assert_eq!(failed.status, SandboxStatus::Failed);
    assert_eq!(failed.failure.as_ref().unwrap().class, "terminal_security");
    assert!(failed.runtime.is_none());
    let raw = row.find_one(filter.clone()).await.unwrap().unwrap();
    assert_eq!(
        raw.get_str("op_committed_phase").unwrap(),
        "fencing_rollback"
    );
    assert!(raw.get_bool("owner_slot_released").unwrap());
    assert!(raw.contains_key("op_terminal_result"));
    assert_eq!(
        worker
            .run_due_in(SystemTime::now(), &routing)
            .await
            .unwrap(),
        0
    );
    assert_eq!(row.find_one(filter).await.unwrap().unwrap(), raw);
    provider.assert_absent_and_one_delete(!hold_claim);
    provider.assert_no_bootstrap_or_credential_delivery();
    database.drop().await.unwrap();
}
