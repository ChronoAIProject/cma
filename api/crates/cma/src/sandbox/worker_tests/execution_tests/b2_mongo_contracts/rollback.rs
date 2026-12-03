use super::*;
use crate::sandbox::worker::fenced_timeout::{FencedTimeoutGuard, Outcome};

pub(super) fn assert_prepared_attachment(
    agent: &Document,
    parent: &Sandbox,
    result: &layer3_adapter::wire::v4::PrepareAgentResourcesResponse,
) {
    let runtime = parent.runtime.as_ref().unwrap();
    let generation = i64::try_from(runtime.provision_generation.unwrap()).unwrap();
    let conversation_id: &str = result.receipt.conversation_id.0.as_ref();
    assert_eq!(
        agent.get_document("runtime_attachment").unwrap(),
        &doc! {
            "version": 1_i64,
            "runtime_id": &runtime.runtime_id,
            "provision_generation": generation,
            "boot_id": runtime.boot_id.as_deref().unwrap(),
            "rt_op_id": &result.receipt.rt_op_id,
            "authority_fence": i64::try_from(result.authority_fence).unwrap(),
            "conversation_id": conversation_id,
            "conversation_generation": generation,
            "stream_id": result.receipt.output_stream_id.to_string(),
        }
    );
}

pub(super) async fn ten_failed_creates_release_owner_slot_for_the_eleventh() {
    let (store, database) = create_store().await;
    let harness = Harness::new(Vec::new(), 0, Duration::ZERO).await;
    let phases = store.sandbox_phases("provisioning");
    let clock = || mongodb::bson::DateTime::now().timestamp_millis();
    let guard = FencedTimeoutGuard::new(&phases, &clock);
    for _ in 0..10 {
        let sandbox = harness.create().await;
        let at = sandbox.created_at.clone();
        let ctx = admit(&store, sandbox, &at).await;
        let outcome = guard
            .run(
                &ctx,
                async { Err(PhaseBError::Fatal) },
                async |fenced| {
                    let proof = harness
                        .worker
                        .fence_create_allocation(&store, fenced)
                        .await?
                        .expect("R1 closed an undispatched cold allocation");
                    let result = harness
                        .worker
                        .capture_create_rollback(&store, fenced, proof)
                        .await?;
                    Ok(result.map(|(proof, receipt)| (proof, (fenced.clone(), receipt))))
                },
                async |()| panic!("failed create must not publish success"),
                async |(proof, (fenced, receipt)), cause| {
                    store
                        .commit_create_rollback(&fenced, proof, cause, receipt, &at)
                        .await
                },
            )
            .await
            .unwrap();
        assert_eq!(outcome, Outcome::RolledBack);
    }
    // The setup service's in-memory quota does not observe Mongo rollbacks.
    let eleventh_harness = Harness::new(Vec::new(), 0, Duration::ZERO).await;
    let sandbox = eleventh_harness.create().await;
    let at = sandbox.created_at.clone();
    let eleventh = admit(&store, sandbox, &at).await;
    assert!(store
        .read_executing_create(&eleventh)
        .await
        .unwrap()
        .is_some());
    assert_eq!(
        database
            .collection::<Document>("sandboxes")
            .count_documents(
                doc! {"status": "failed", "owner_slot_released": true, "op_create_no_home": true}
            )
            .await
            .unwrap(),
        10
    );
    database.drop().await.unwrap();
}

pub(super) async fn lost_mint_reply_then_retire_closes_late_issuance() {
    use crate::auth::keys::KeyIssuer;
    use crate::dependency_test_support::{finish, Peer};
    use crate::outbox::credential::{tests::HeldMint, CredentialRetirement, CredentialSettlement};
    use crate::sandbox::credential::OwnerTokenSource;
    use crate::sandbox::native_retire::{RetireRequest, RetirementOutcome};
    use crate::store::outbox_debts::{CredentialTarget, PreparedMintIdentity};
    use serde_json::json;

    struct Grant;
    #[async_trait::async_trait]
    impl OwnerTokenSource for Grant {
        async fn token_for(&self, _: &SubjectId) -> Result<Option<SecretValue>, String> {
            Ok(Some(SecretValue::new("synthetic-owner-grant".into())))
        }
    }

    let (store, database) = create_store().await;
    let harness = Harness::new(Vec::new(), 0, Duration::ZERO).await;
    let parent = harness.create().await;
    let owner = parent.owner.clone();
    let ctx = admit(&store, parent, &layer2_core::now_rfc3339()).await;
    let key = ctx.keys().credential_issuance_key().to_string();
    let mut peer = Peer::start().await;
    let issuer = Arc::new(KeyIssuer::new(
        reqwest::Client::new(),
        &peer.origin,
        "fixture",
    ));
    let prepare = tokio::spawn({
        let (issuer, key, owner) = (issuer.clone(), key.clone(), owner.clone());
        async move {
            issuer
                .prepare_mint(
                    &key,
                    &owner,
                    "synthetic-owner-grant",
                    &[ServiceId::new("fixture-service")],
                )
                .await
        }
    });
    peer.next().await.json(json!([
        {"id": "fixture-service", "slug": "fixture-service", "is_active": true}
    ]));
    let scope = peer.next().await;
    let body = serde_json::from_slice(&scope.body).unwrap();
    scope.json(crate::auth::keys::scope_plan_fixture(
        owner.as_str(),
        &body,
        &["fixture-node"],
    ));
    let prepared = finish(prepare).await.unwrap();
    let digest = prepared.request_digest().to_owned();
    let provider_identity = issuer.provider_identity();
    store
        .sandbox_phases("provisioning")
        .reserve_create_mint(
            &ctx,
            &owner,
            &PreparedMintIdentity {
                provider_identity: provider_identity.clone(),
                request_digest: digest.clone(),
            },
        )
        .await
        .unwrap();
    let dispatch = tokio::spawn(async move { prepared.dispatch().await });
    let mut held = HeldMint::new(peer.next().await, &key, owner.as_str(), &digest);

    let retire = RetireRequest {
        sandbox_id: &ctx.sandbox_id,
        owner: &owner,
        op_id: "retire-mint-fixture",
        member: "fixture-retire-worker",
        now_ms: mongodb::bson::DateTime::now().timestamp_millis(),
    };
    assert!(matches!(
        store.seal_retirement(&retire).await.unwrap(),
        RetirementOutcome::Sealed(_)
    ));
    assert!(store.read_executing_create(&ctx).await.unwrap().is_none());

    let settle = tokio::spawn(async move {
        CredentialRetirement {
            issuer: &issuer,
            grants: &Grant,
            exact_keys: None,
            settlement: CredentialSettlement::Receipts,
        }
        .retire_credential(
            &owner,
            &CredentialTarget::Mint {
                mint_op_id: key,
                provider_identity,
                request_digest: digest,
            },
            None,
            &|| true,
        )
        .await
    });
    let terminal = held.seal(peer.next().await);
    assert_eq!(terminal["state"], "no_issuance");
    assert!(finish(settle).await.is_ok());
    assert_eq!(held.release(), 0);
    assert_eq!(finish(dispatch).await.unwrap_err().http_status, Some(409));
    database.drop().await.unwrap();
}

pub(super) async fn initial_runtime_release_preserves_admitted_agent_digest_after_release_advances()
{
    use crate::store::{CreateResult, LifecycleBehavior, LifecycleInput, MongoAgentLifecycleStore};
    use layer2_core::profiles::private_sandbox_profile_id;
    use layer2_core::sandbox::SandboxRuntimeImageOrigin;

    let (mut store, database) = create_store().await;
    let harness = Harness::new(Vec::new(), 0, Duration::ZERO).await;
    let image = |digest: char| {
        format!(
            "registry.example/runtime@sha256:{}",
            digest.to_string().repeat(64)
        )
    };
    let admitted_image = image('a');
    let current_image = image('b');
    store.runtime_image_origin_enabled = true;
    store = store.with_managed_runtime_version(admitted_image.clone());
    let mut sandbox = harness.create().await;
    let key = "fixture-release-admission";
    let operations = MongoAgentLifecycleStore::open(&database).await.unwrap();
    let input = LifecycleInput {
        behavior: LifecycleBehavior::PromptRepository,
        request: serde_json::from_value(serde_json::json!({
            "name": "Fixture Desktop", "desktop": true, "initial_message": "fixture task"
        }))
        .unwrap(),
        resolved_image: Some(admitted_image.clone()),
        capacity: None,
        managed_agent_instructions: None,
        setup_message: None,
        sandbox_availability: Default::default(),
        capabilities: vec![],
        actor: None,
    };
    let CreateResult::Created(operation_id) =
        operations.create(&sandbox.owner, key, input).await.unwrap()
    else {
        panic!("expected a new Desktop lifecycle operation");
    };
    let operation = operations.claim(&operation_id).await.unwrap().unwrap();
    let lease = operation.lease().unwrap();
    sandbox.origin = SandboxOrigin::Lifecycle { operation_id };
    sandbox.profile.id =
        private_sandbox_profile_id(&sandbox.owner, &format!("agent-manager:{key}:sandbox"))
            .unwrap();
    sandbox.profile.content.runtime_image = Some(admitted_image.clone());
    sandbox.profile.digest =
        layer2_core::profiles::content_digest(&sandbox.profile.content).unwrap();
    let at = layer2_core::now_rfc3339();
    let id = sandbox.id.clone();
    let name = SandboxAdmissionName::Allocate(sandbox.name.clone());
    let request = SandboxAdmission::new(sandbox, name, 1, at)
        .unwrap()
        .with_lifecycle_lease(&lease.token);
    store.admit_sandbox(request).await.unwrap();
    let ctx = store
        .read_admitted_sandbox_operation(&id, layer2_core::sandbox_shard_id(id.as_str()))
        .await
        .unwrap()
        .unwrap();
    let parent = store.read_executing_create(&ctx).await.unwrap().unwrap();
    assert_eq!(
        parent.lifecycle.runtime_image_origin,
        Some(SandboxRuntimeImageOrigin::ManagedDesktop)
    );
    let original =
        harness.worker_with_runtime_image("original", harness.adapter.clone(), &admitted_image);
    let successor =
        harness.worker_with_runtime_image("successor", harness.adapter.clone(), &current_image);
    for worker in [original, successor] {
        let request = worker.cold_provision_request(&ctx, &parent).await.unwrap();
        assert_eq!(request.generation, ctx.runtime_generation);
        assert_eq!(
            request.spec.runtime_image.as_deref(),
            Some(admitted_image.as_str())
        );
        assert_eq!(request.released.unwrap().agent, admitted_image);
    }
    database.drop().await.unwrap();
}

pub(super) fn fixture_home(id: &SandboxId) -> layer2_core::sandbox::SandboxHome {
    let mut home = layer2_core::sandbox::SandboxHome::reserve(
        id,
        layer3_adapter::HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "fixture-storage".into(),
            capacity_gib: 64,
            template_name: "fixture-template".into(),
            template_generation: "fixture-generation".into(),
        },
    )
    .unwrap();
    home.request.scope = Some(
        layer3_adapter::HomeVolumeScope::from_authority("b2-test-storage", &["b2-test-controller"])
            .unwrap(),
    );
    home.bind(layer3_adapter::HomeVolumeReceipt {
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "original-home".into(),
        storage_generation: "original-generation".into(),
        native_authority: None,
    })
    .unwrap();
    home
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum HomeInterruption {
    BeforeDispatch,
    AfterDispatch,
}

pub(super) async fn verify_create_rollback(
    interruption: HomeInterruption,
    source: bootstrap::Source,
) {
    use crate::sandbox::credential::tests::RoutedCredentialProvider;
    use bootstrap::Source;

    let supplied = source != Source::Managed;
    let (store, database) = create_store().await;
    let harness = Harness::new(Vec::new(), 0, Duration::ZERO).await;
    let mut admitted = harness.create().await;
    let now = layer2_core::now_rfc3339();
    let custody = Arc::new(store.create_credential_custody_fixture().await);
    let binding = if source == Source::Binding {
        Some(bootstrap::stage_binding(&database, &*custody, &mut admitted, &now).await)
    } else {
        None
    };
    let id = admitted.id.clone();
    if source == Source::Provided {
        use layer2_core::sandbox::{binding::ProvidedCredential, SandboxCredentialSource};

        let key = ProvidedCredential::new("nyx_fixture_supplied_0000000000000001".into()).unwrap();
        admitted.credential.source = SandboxCredentialSource::Provided {
            key_sha256: key.sha256(),
        };
        let material =
            ManagedSandboxCredentials::provided_material(&id, &admitted.owner, &[], &key).unwrap();
        custody.insert(material).await.unwrap();
    }
    admitted.work.execution = Some(Default::default());
    let ctx = bootstrap::admit_with_binding(&store, admitted, &now, binding.as_ref()).await;
    store.begin_cold_create_allocation(&ctx).await.unwrap();
    let mut parent = store.read_executing_create(&ctx).await.unwrap().unwrap();
    let home = fixture_home(&id);
    let attachment = home.attachment().unwrap();
    let mut reservation = home;
    reservation.receipt = None;
    parent.lifecycle.home = Some(Box::new(reservation));
    let revision = parent.revision;
    parent.revision += 1;
    assert_eq!(
        store
            .save_cold_create_progress(&ctx, revision, &parent)
            .await
            .unwrap(),
        cma_am_mongo_primitives::guarded::TransitionOutcome::Applied
    );
    if interruption == HomeInterruption::AfterDispatch {
        assert_eq!(
            store
                .begin_cold_home_dispatch(&ctx, &attachment.request)
                .await
                .unwrap(),
            cma_am_mongo_primitives::guarded::TransitionOutcome::Applied
        );
    }
    let changed_provider = harness.worker_with_adapter(
        "changed-provider",
        Arc::new(CodexAdapter::with_backend(
            harness.backend.clone(),
            CodexSandboxSpec::default(),
        )),
    );
    let recovery = harness.worker_with_adapter(
        "replacement",
        Arc::new(
            CodexAdapter::with_backend(harness.backend.clone(), CodexSandboxSpec::default())
                .with_home_volumes(Arc::new(InstallationHome(attachment))),
        ),
    );
    let phases = store.sandbox_phases("provisioning");
    let mint = crate::store::outbox_debts::PreparedMintIdentity {
        provider_identity: "fixture-mint-authority".into(),
        request_digest: "a".repeat(64),
    };
    if !supplied {
        phases
            .reserve_create_mint(&ctx, &parent.owner, &mint)
            .await
            .unwrap();
    }

    let read_parent = || database.collection::<Document>("sandboxes");
    let debts =
        database.collection::<Document>(cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS);
    let debt_filter = doc! {"sandbox_id": id.as_str()};
    assert_eq!(
        debts
            .count_documents(doc! {"sandbox_id": id.as_str(), "status": "guard_pending"})
            .await
            .unwrap(),
        u64::from(!supplied)
    );
    let now_ms = || mongodb::bson::DateTime::now().timestamp_millis();
    let guard = FencedTimeoutGuard::new(&phases, &now_ms);
    let credentials = RoutedCredentialProvider::new(custody.clone()).await;
    let outcome = guard
        .run(
            &ctx,
            async {
                if source == Source::Binding {
                    changed_provider
                        .execute_cold_create_in_fixture_scope(
                            &store,
                            Some(credentials.controller.as_ref()),
                            &custody,
                            &ctx,
                        )
                        .await
                        .map(|_| ())
                } else {
                    Err(PhaseBError::Fatal)
                }
            },
            async |fenced| {
                assert!(allocation_proof(fenced, 1).is_none());
                assert!(recovery
                    .fence_create_allocation(&store, fenced)
                    .await?
                    .is_none());
                let proof = allocation_proof(fenced, 0).unwrap();
                let parent = read_parent()
                    .find_one(doc! {"_id": id.as_str()})
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(parent.get_str("status").unwrap(), "provisioning");
                assert!(!parent.get_bool("owner_slot_released").unwrap_or(false));
                let (proof, receipt) = recovery
                    .capture_create_rollback(&store, fenced, proof)
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(
                    receipt.observed_home.is_some(),
                    interruption == HomeInterruption::AfterDispatch
                );
                Ok(Some((proof, (fenced.clone(), receipt))))
            },
            async |()| panic!("refused create cannot publish success"),
            async |(proof, (fenced, receipt)), cause| {
                let replay = crate::sandbox::worker::native_create::CreateRollbackReceipt {
                    parent: receipt.parent.clone(),
                    startup: None,
                    observed_home: receipt.observed_home.clone(),
                    claim_cleanup: receipt.claim_cleanup.clone(),
                };
                let applied = store
                    .commit_create_rollback(&fenced, proof, cause, receipt, &now)
                    .await?;
                assert_eq!(applied, Confirmed::Applied(()));
                let reopened = MongoSandboxStore::open(database.client(), database.name())
                    .await
                    .unwrap();
                let later = layer2_core::rfc3339_at(SystemTime::now() + Duration::from_secs(2));
                let proof = allocation_proof(&fenced, 0).unwrap();
                assert_eq!(
                    reopened
                        .commit_create_rollback(&fenced, proof, cause, replay, &later)
                        .await?,
                    Confirmed::Replayed(()),
                );
                Ok(applied)
            },
        )
        .await
        .unwrap();
    assert_eq!(outcome, Outcome::RolledBack);
    let failed = read_parent()
        .find_one(doc! {"_id": id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(failed.get_str("status").unwrap(), "failed");
    assert!(failed.get_bool("owner_slot_released").unwrap());
    assert_eq!(
        failed
            .get_document("owner_slot_release_origin")
            .unwrap()
            .get_i64("op_fence")
            .unwrap(),
        1
    );
    if let Some(binding) = binding {
        assert!(credentials.mint_requests().is_empty());
        assert_eq!(
            custody
                .get(&binding.sandbox_id, 1)
                .await
                .unwrap()
                .unwrap()
                .source,
            binding.credential_source(),
        );
        assert!(database
            .collection::<Document>("workspaces")
            .find_one(doc! {"_id": binding.workspace_id.as_str(), "status": "ready"})
            .await
            .unwrap()
            .is_none());
    }
    let has_home_debt = interruption != HomeInterruption::BeforeDispatch;
    assert_eq!(
        debts.count_documents(debt_filter).await.unwrap(),
        u64::from(!supplied) + u64::from(has_home_debt)
    );
    for (kind, expected) in [
        ("credential_revoke", u64::from(!supplied)),
        ("home_storage_release", u64::from(has_home_debt)),
    ] {
        assert_eq!(
            debts
                .count_documents(
                    doc! {"sandbox_id": id.as_str(), "kind": kind, "status": "pending"}
                )
                .await
                .unwrap(),
            expected
        );
    }
    database.drop().await.unwrap();
}
