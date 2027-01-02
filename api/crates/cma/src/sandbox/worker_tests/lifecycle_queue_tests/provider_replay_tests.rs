use super::*;
use crate::sandbox::runtime_attachment::retained_runtime_request;
use crate::sandbox::scoped_sandbox_effects::SandboxReceiver;
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::sandbox::worker_tests::lifecycle_queue_tests::retained_provider_fixture::RetainedFixtureReceiver;
use crate::store::sandbox_maintenance::mongo_integration_tests::database;
use layer3_adapter::{
    AdapterError, RetainedStartupPolicyControl, RetainedStartupPolicyPredecessor,
    RetainedStartupPolicyReadback, RetainedStartupPolicyUpgrade, RuntimeAdoptionRequest,
    RuntimeProvisionRequest, RuntimeStartupPolicyObservation, RuntimeStatus,
    RuntimeTransitionAction, RuntimeTransitionPermit,
};

#[path = "revive_peer_tests.rs"]
mod revive_peer_tests;

#[async_trait::async_trait]
impl RetainedStartupPolicyControl for RetainedRuntimeObservation {
    async fn inspect_retained_startup_policy(
        &self,
        request: &RuntimeAdoptionRequest,
    ) -> layer3_adapter::Result<RetainedStartupPolicyPredecessor> {
        assert!(
            !self.resumed.load(Ordering::SeqCst),
            "a resumed provider must reconcile its stored permit"
        );
        self.stopped_inspections.fetch_add(1, Ordering::SeqCst);
        let home = request.spec.home_volume.as_ref().unwrap();
        let mut observation = RetainedStartupPolicyPredecessor {
            uid: home
                .receipt
                .native_authority
                .as_ref()
                .unwrap()
                .sandbox_uid
                .clone(),
            resource_version: "fixture-version".into(),
            request_sha256: "a".repeat(64),
            home_identity: home.identity().unwrap(),
            image: request.expected_image.clone().unwrap(),
            generation: request.generation,
            journal_recovery: false,
        };
        if let Some(change) = self.change_stopped_observation {
            change(&mut observation);
        }
        Ok(observation)
    }

    async fn upgrade_retained_runtime_policy(
        &self,
        _: &RuntimeAdoptionRequest,
        _: &RuntimeProvisionRequest,
        _: &RetainedStartupPolicyUpgrade<'_>,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        Err(AdapterError::Rejected(
            "ordinary Revive cannot update the image".into(),
        ))
    }

    async fn verify_retained_startup_policy(
        &self,
        _: &RuntimeHandle,
        _: &RetainedStartupPolicyReadback<'_>,
    ) -> layer3_adapter::Result<RuntimeStartupPolicyObservation> {
        Err(AdapterError::Rejected(
            "ordinary Revive cannot update the image".into(),
        ))
    }
}

async fn admit_fixture(
    store: &MongoSandboxStore,
    custody: &Arc<MongoSandboxCredentialStore>,
) -> (Sandbox, OperationContext) {
    let at = layer2_core::now_rfc3339();
    let (original, _) = store
        .admit_provided_credential_pause_fixture(custody, &at)
        .await;
    let shard = layer2_core::sandbox_shard_id(original.id.as_str());
    let pause = store
        .read_admitted_sandbox_operation(&original.id, shard)
        .await
        .unwrap()
        .unwrap();
    let store = Arc::new(store.clone());
    let adapter = Arc::new(RetainedRuntimeObservation::default());
    adapter.confirm_compute_absence();
    let worker = retained_worker(store.clone(), adapter.clone()).await;
    let effects = retained_effects(&worker, store.clone(), adapter.clone(), custody.clone()).await;
    let receiver = Arc::new(RetainedFixtureReceiver {
        store: store.clone(),
    });
    worker
        .install_scoped_operations(store.clone(), SandboxReceiver(receiver), effects)
        .unwrap();
    assert_eq!(worker.run_due(SystemTime::now()).await.unwrap(), 1);
    let paused = store.get_sandbox(&original.id).await.unwrap().unwrap();
    assert_eq!(paused.status, SandboxStatus::Paused);
    assert_eq!(adapter.stopped_inspections.load(Ordering::SeqCst), 0);
    assert_eq!(adapter.transition_preparations.load(Ordering::SeqCst), 1);
    assert_eq!(adapter.suspend_calls(), 1);
    assert!(store
        .read_pause_suspend_replay(&pause)
        .await
        .unwrap()
        .is_none());
    let reviving = store
        .admit_provided_credential_revive_fixture(&paused, &layer2_core::now_rfc3339())
        .await;
    let ctx = store
        .read_admitted_sandbox_operation(&reviving.id, shard)
        .await
        .unwrap()
        .unwrap();
    (reviving, ctx)
}

fn replacement_status(sandbox: &Sandbox, ctx: &OperationContext) -> RuntimeStatus {
    serde_json::from_value(serde_json::json!({
        "sandbox_id": sandbox.id.as_str(),
        "generation": ctx.runtime_generation,
        "home_identity": sandbox.retained_home_recovery().unwrap().home_identity,
        "boot_id": "b".repeat(32),
        "installation_ready": true,
        "credential_ready": true,
        "restore_pending": false,
        "agent_processes": 0,
    }))
    .unwrap()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn registered_revive_reconciles_resume_before_and_after_provider_application() {
    use mongodb::bson::{doc, Document};

    for provider_already_applied in [false, true] {
        let (client, name, store) = database().await;
        let store = Arc::new(store);
        let custody =
            Arc::new(MongoSandboxStore::retained_revive_fixture_custody(&client, &name).await);
        let (reviving, previous) = admit_fixture(&store, &custody).await;
        let source = reviving.retained_runtime_binding().unwrap();
        let native = reviving
            .lifecycle
            .home
            .as_ref()
            .unwrap()
            .receipt
            .as_ref()
            .unwrap()
            .native_authority
            .as_ref()
            .unwrap();
        let permit = RuntimeTransitionPermit {
            runtime: RuntimeHandle(source.runtime_id.clone()),
            generation: source.provision_generation.unwrap(),
            controller_uid: native.sandbox_uid.clone(),
            resource_version: "fixture-version".into(),
            operation_id: previous
                .keys()
                .supervisor_operation_key("revive.resume")
                .to_string(),
            action: RuntimeTransitionAction::Resume,
        };
        assert_eq!(
            store
                .retained_transition_permit(&previous, &reviving, Some(&permit))
                .await
                .unwrap(),
            Confirmed::Applied(Some(permit.clone()))
        );
        let adapter = Arc::new(RetainedRuntimeObservation {
            reopen_runtime: Some(replacement_status(&reviving, &previous)),
            expected_resume_image: Some(source.runtime_version.clone()),
            ..Default::default()
        });
        if provider_already_applied {
            // The predecessor physically resumes under the durable permit, but
            // stops before it can record the replacement dispatch.
            let predecessor = retained_worker(store.clone(), adapter.clone()).await;
            let mut missing_home = reviving.clone();
            missing_home.lifecycle.home_recovery = None;
            let refused = predecessor.resume_retained_sandbox(
                &store, &previous, &missing_home, "foreign-image", previous.runtime_generation, None,
            ).await;
            assert!(matches!(refused, Err(crate::sandbox::worker::lifecycle::support::RetainedEffectError::Adapter(
                AdapterError::Rejected(message)
            )) if message == "Op 7 retained image changed"));
            let refused = predecessor.resume_retained_sandbox(
                &store, &previous, &missing_home, &source.runtime_version, previous.runtime_generation, None,
            ).await;
            assert!(matches!(refused, Err(crate::sandbox::worker::lifecycle::support::RetainedEffectError::Adapter(
                AdapterError::Rejected(message)
            )) if message == "Op 7 retained home is absent"));
            assert_eq!(adapter.resume_calls.load(Ordering::SeqCst), 0);
            let (handle, observed) = retained_fixture_scope(
                &store,
                &previous,
                "fixture-version",
                predecessor.resume_retained_sandbox(
                    &store,
                    &previous,
                    &reviving,
                    &source.runtime_version,
                    previous.runtime_generation,
                    None,
                ),
            )
            .await
            .unwrap();
            assert_eq!(handle, permit.runtime);
            assert_eq!(observed, replacement_status(&reviving, &previous));
            assert_eq!(adapter.resume_calls.load(Ordering::SeqCst), 1);
            assert!(adapter.resumed.load(Ordering::SeqCst));
            assert_eq!(
                adapter.physical_transitions.lock().unwrap().as_slice(),
                std::slice::from_ref(&permit)
            );
        } else {
            assert_eq!(adapter.resume_calls.load(Ordering::SeqCst), 0);
            assert!(!adapter.resumed.load(Ordering::SeqCst));
            assert!(adapter.physical_transitions.lock().unwrap().is_empty());
        }
        assert_eq!(
            store.read_revive_resume_replay(&previous).await.unwrap(),
            Some(permit.clone())
        );
        assert!(store
            .read_revive_receiver_dispatch(&previous)
            .await
            .unwrap()
            .is_none());
        let collection = client.database(&name).collection::<Document>("sandboxes");
        assert_eq!(collection.update_one(doc! {"_id": reviving.id.as_str()}, doc! {
            "$set": {"op_lease.owner_member": "previous-member", "op_lease.lease_until_ms": 0_i64}
        }).await.unwrap().modified_count, 1);
        let worker = retained_worker(store.clone(), adapter.clone()).await;
        let effects =
            retained_effects(&worker, store.clone(), adapter.clone(), custody.clone()).await;
        let receiver = Arc::new(RetainedFixtureReceiver {
            store: store.clone(),
        });
        worker
            .install_scoped_operations(store.clone(), SandboxReceiver(receiver), effects)
            .unwrap();
        assert_eq!(worker.run_due(SystemTime::now()).await.unwrap(), 1);
        let active = store.get_sandbox(&reviving.id).await.unwrap().unwrap();
        assert_eq!(active.status, SandboxStatus::Active);
        assert_eq!(
            active.runtime.as_ref().unwrap().runtime_id,
            source.runtime_id
        );
        assert_eq!(
            active.runtime.as_ref().unwrap().boot_id.as_deref(),
            Some("b".repeat(32).as_str())
        );
        assert_eq!(
            adapter.resume_calls.load(Ordering::SeqCst),
            1 + usize::from(provider_already_applied)
        );
        assert_eq!(
            adapter.physical_transitions.lock().unwrap().as_slice(),
            std::slice::from_ref(&permit)
        );
        assert!(adapter.resumed.load(Ordering::SeqCst));
        assert_eq!(adapter.stopped_inspections.load(Ordering::SeqCst), 0);
        assert_eq!(adapter.received_credentials.lock().unwrap().len(), 1);
        assert!(store
            .read_revive_resume_replay(&previous)
            .await
            .unwrap()
            .is_none());
        client.database(&name).drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn registered_revive_refuses_changed_stopped_provider_version_before_reservation() {
    let (client, name, store) = database().await;
    let store = Arc::new(store);
    let custody =
        Arc::new(MongoSandboxStore::retained_revive_fixture_custody(&client, &name).await);
    let (reviving, ctx) = admit_fixture(&store, &custody).await;
    let adapter = Arc::new(RetainedRuntimeObservation {
        reopen_runtime: Some(replacement_status(&reviving, &ctx)),
        expected_resume_image: Some(
            reviving
                .retained_runtime_binding()
                .unwrap()
                .runtime_version
                .clone(),
        ),
        provider_version_after_observation: Some("changed-version".into()),
        ..Default::default()
    });
    let worker = retained_worker(store.clone(), adapter.clone()).await;
    let effects = retained_effects(&worker, store.clone(), adapter.clone(), custody).await;
    let receiver = Arc::new(RetainedFixtureReceiver {
        store: store.clone(),
    });
    worker
        .install_scoped_operations(store.clone(), SandboxReceiver(receiver), effects)
        .unwrap();
    adapter.confirm_compute_absence();
    let _ = worker.run_due(SystemTime::now()).await.unwrap();
    assert!(adapter.stopped_inspections.load(Ordering::SeqCst) >= 1);
    assert_eq!(adapter.resume_calls.load(Ordering::SeqCst), 0);
    assert!(!adapter.resumed.load(Ordering::SeqCst));
    assert!(adapter.physical_transitions.lock().unwrap().is_empty());
    assert!(adapter.received_credentials.lock().unwrap().is_empty());
    assert!(store
        .read_revive_resume_replay(&ctx)
        .await
        .unwrap()
        .is_none());
    let current = store.get_sandbox(&reviving.id).await.unwrap().unwrap();
    assert_eq!(current.lifecycle.home, reviving.lifecycle.home);
    assert!(current.runtime.is_none());
    assert_ne!(current.status, SandboxStatus::Active);
    client.database(&name).drop().await.unwrap();
}

struct StoppedPauseReceiver;

#[async_trait::async_trait]
impl crate::sandbox::worker::SandboxReceiverCustody for StoppedPauseReceiver {
    async fn confirm_operation(
        &self,
        _: &layer2_core::agent_ownership::WorkScope<'_>,
        _: &OperationContext,
    ) -> Result<Option<crate::agent_manager::takeover::SandboxOperationAuthority>, SandboxStoreError>
    {
        panic!("a persisted Suspend must reconcile without challenging the stopped boot")
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn registered_pause_reconciles_suspend_without_the_original_receiver() {
    use mongodb::bson::{doc, Document};

    for provider_already_applied in [false, true] {
        let (client, name, store) = database().await;
        let store = Arc::new(store);
        let custody =
            Arc::new(MongoSandboxStore::retained_revive_fixture_custody(&client, &name).await);
        let (original, previous, _, _) = store.admit_retained_pause_fixture().await;
        let pausing = store.get_sandbox(&original.id).await.unwrap().unwrap();
        let source = pausing.runtime.as_ref().unwrap();
        let adoption = retained_runtime_request(&pausing, source, "test").unwrap();
        let adapter = Arc::new(RetainedRuntimeObservation::default());
        let permit = adapter
            .prepare_runtime_transition(
                &adoption,
                previous
                    .keys()
                    .supervisor_operation_key("pause.suspend")
                    .as_str(),
                RuntimeTransitionAction::Suspend,
            )
            .await
            .unwrap();
        assert_eq!(
            store
                .retained_transition_permit(&previous, &pausing, Some(&permit))
                .await
                .unwrap(),
            Confirmed::Applied(Some(permit.clone()))
        );
        if provider_already_applied {
            // The predecessor suspends with the exact persisted permit and
            // stops while the provider absence observation is still pending.
            let predecessor = retained_worker(store.clone(), adapter.clone()).await;
            {
                let pending = retained_fixture_scope(
                    &store,
                    &previous,
                    "fixture-version",
                    predecessor.execute_retained_pause(&store, &previous),
                );
                tokio::pin!(pending);
                tokio::time::timeout(Duration::from_secs(4), async {
                    tokio::select! {
                        () = adapter.checking_absence.notified() => {}
                        result = &mut pending => panic!("Pause returned ahead of provider absence: {:?}", result.err()),
                    }
                })
                .await
                .expect("the predecessor must apply Suspend before observing absence");
            }
            assert_eq!(adapter.suspend_calls(), 1);
            assert_eq!(
                *adapter.suspended_generation.lock().unwrap(),
                Some(adoption.generation)
            );
            assert_eq!(
                adapter.physical_transitions.lock().unwrap().as_slice(),
                std::slice::from_ref(&permit)
            );
        } else {
            assert_eq!(adapter.suspend_calls(), 0);
            assert_eq!(*adapter.suspended_generation.lock().unwrap(), None);
            assert!(adapter.physical_transitions.lock().unwrap().is_empty());
        }
        assert_eq!(
            store.read_pause_suspend_replay(&previous).await.unwrap(),
            Some(permit.clone())
        );
        assert_eq!(
            store
                .get_sandbox(&pausing.id)
                .await
                .unwrap()
                .unwrap()
                .status,
            SandboxStatus::Pausing
        );
        adapter.confirm_compute_absence();

        let collection = client.database(&name).collection::<Document>("sandboxes");
        assert_eq!(collection.update_one(doc! {"_id": pausing.id.as_str()}, doc! {
            "$set": {"op_lease.owner_member": "previous-member", "op_lease.lease_until_ms": 0_i64}
        }).await.unwrap().modified_count, 1);
        let worker = retained_worker(store.clone(), adapter.clone()).await;
        let effects = retained_effects(&worker, store.clone(), adapter.clone(), custody).await;
        worker
            .install_scoped_operations(
                store.clone(),
                SandboxReceiver(Arc::new(StoppedPauseReceiver)),
                effects,
            )
            .unwrap();
        assert_eq!(worker.run_due(SystemTime::now()).await.unwrap(), 1);
        let paused = store.get_sandbox(&pausing.id).await.unwrap().unwrap();
        assert_eq!(paused.status, SandboxStatus::Paused);
        assert!(paused.runtime.is_none());
        assert_eq!(paused.retained_runtime_binding(), Some(source));
        assert_eq!(paused.lifecycle.home, original.lifecycle.home);
        assert_eq!(
            adapter.suspend_calls(),
            1 + usize::from(provider_already_applied)
        );
        assert_eq!(
            adapter.physical_transitions.lock().unwrap().as_slice(),
            std::slice::from_ref(&permit)
        );
        assert_eq!(
            *adapter.suspended_generation.lock().unwrap(),
            Some(adoption.generation)
        );
        assert!(store
            .read_pause_suspend_replay(&previous)
            .await
            .unwrap()
            .is_none());
        client.database(&name).drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn stopped_revive_source_refuses_each_wrong_provider_observation() {
    use mongodb::bson::{doc, Document};

    let (client, name, store) = database().await;
    let store = Arc::new(store);
    let custody =
        Arc::new(MongoSandboxStore::retained_revive_fixture_custody(&client, &name).await);
    let (reviving, ctx) = admit_fixture(&store, &custody).await;
    let rows = client.database(&name).collection::<Document>("sandboxes");
    let identity = doc! { "_id": reviving.id.as_str() };
    let original = rows.find_one(identity.clone()).await.unwrap().unwrap();

    type ChangeObservation = fn(&mut RetainedStartupPolicyPredecessor);
    let cases: [(&str, Option<ChangeObservation>); 6] = [
        ("exact observation", None),
        ("controller", Some(|observed| observed.uid.push_str("-wrong"))),
        ("home", Some(|observed| observed.home_identity.push_str("-wrong"))),
        ("generation", Some(|observed| observed.generation ^= 1)),
        ("image", Some(|observed| observed.image.push_str("-wrong"))),
        ("version", Some(|observed| observed.resource_version.clear())),
    ];
    for (case_name, change_stopped_observation) in cases {
        let adapter = Arc::new(RetainedRuntimeObservation {
            change_stopped_observation,
            ..Default::default()
        });
        let worker = retained_worker(store.clone(), adapter.clone()).await;
        let observation = worker
            .prove_stopped_without_revive_launch(&store, &ctx, &|| true)
            .await
            .unwrap();
        assert_eq!(
            observation.is_some(),
            change_stopped_observation.is_none(),
            "{case_name}"
        );
        assert_eq!(
            adapter.stopped_inspections.load(Ordering::SeqCst),
            1,
            "{case_name}"
        );
        assert_eq!(
            adapter.transition_preparations.load(Ordering::SeqCst),
            0,
            "{case_name}"
        );
        assert_eq!(adapter.resume_calls.load(Ordering::SeqCst), 0, "{case_name}");
        assert!(
            adapter.physical_transitions.lock().unwrap().is_empty(),
            "{case_name}"
        );
        assert_eq!(
            rows.find_one(identity.clone()).await.unwrap().as_ref(),
            Some(&original),
            "{case_name}"
        );
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn fresh_resume_requires_stopped_provider_before_reserving_a_permit() {
    use crate::sandbox::worker::lifecycle::support::RetainedEffectError;
    use crate::sandbox::worker_tests::lifecycle_queue_tests::retained_provider_fixture::retained_fixture_scope_with_validity;

    let (client, name, store) = database().await;
    let store = Arc::new(store);
    let custody =
        Arc::new(MongoSandboxStore::retained_revive_fixture_custody(&client, &name).await);
    let (reviving, ctx) = admit_fixture(&store, &custody).await;
    let image = &reviving.retained_runtime_binding().unwrap().runtime_version;

    for (observed_version, changed_uid, changed_version) in [
        (None, None, None),
        (Some("fixture-version"), Some("changed-controller"), None),
        (Some("fixture-version"), None, Some("changed-version")),
    ] {
        let adapter = Arc::new(RetainedRuntimeObservation {
            provider_uid_after_observation: changed_uid.map(str::to_owned),
            provider_version_after_observation: changed_version.map(str::to_owned),
            ..Default::default()
        });
        let worker = retained_worker(store.clone(), adapter.clone()).await;
        let result = retained_fixture_scope_with_validity(
            &store,
            &ctx,
            observed_version,
            Duration::from_secs(1),
            worker.resume_retained_sandbox(
                &store,
                &ctx,
                &reviving,
                image,
                ctx.runtime_generation,
                None,
            ),
        )
        .await;
        match observed_version {
            None => assert!(matches!(result, Err(RetainedEffectError::CustodyLost))),
            Some(_) => assert!(matches!(
                result,
                Err(RetainedEffectError::Adapter(AdapterError::Rejected(message)))
                    if message == "Op 7 retained provider revision changed before Resume admission"
            )),
        }
        assert_eq!(
            adapter.transition_preparations.load(Ordering::SeqCst),
            usize::from(observed_version.is_some())
        );
        assert_eq!(adapter.resume_calls.load(Ordering::SeqCst), 0);
        assert!(store
            .read_revive_resume_replay(&ctx)
            .await
            .unwrap()
            .is_none());
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn registered_revive_checks_credit_before_resume_and_reuses_dispatched_boot() {
    use crate::store::FreshRuntimeStanding;
    use cma_core_store::credit_standing::CreditAdmission;

    let (client, name, store) = database().await;
    let store = Arc::new(store);
    let custody =
        Arc::new(MongoSandboxStore::retained_revive_fixture_custody(&client, &name).await);
    let (reviving, ctx) = admit_fixture(&store, &custody).await;
    let source = reviving.retained_runtime_binding().unwrap();
    let status = replacement_status(&reviving, &ctx);
    let adapter = Arc::new(RetainedRuntimeObservation {
        reopen_runtime: Some(status.clone()),
        expected_resume_image: Some(source.runtime_version.clone()),
        ..Default::default()
    });
    let worker = retained_worker(store.clone(), adapter.clone()).await;
    let attempt = || {
        retained_fixture_scope(
            &store,
            &ctx,
            "fixture-version",
            worker.resume_retained_sandbox(
                &store,
                &ctx,
                &reviving,
                &source.runtime_version,
                ctx.runtime_generation,
                None,
            ),
        )
    };

    // Apply restriction after the durable Revive admission.
    let standing = Arc::new(FreshRuntimeStanding::new(CreditAdmission::Restricted));
    store.install_credit_standing(standing.clone()).unwrap();
    let refusal = layer2_core::sandbox::store::SandboxStoreError::CreditRestricted.to_string();
    assert_eq!(
        attempt().await.unwrap_err().to_string(),
        AdapterError::Rejected(refusal).to_string(),
    );
    assert_eq!(adapter.resume_calls.load(Ordering::SeqCst), 0);
    let original_permit = store.read_revive_resume_replay(&ctx).await.unwrap().unwrap();
    assert!(store.read_revive_receiver_dispatch(&ctx).await.unwrap().is_none());

    // The original permit can now be observed, but the outage still rules out a send.
    standing.set(CreditAdmission::Unavailable);
    assert_eq!(
        attempt().await.unwrap_err().to_string(),
        AdapterError::Unavailable("owner credit standing is unavailable".into()).to_string(),
    );
    assert_eq!(adapter.resume_calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        store.read_revive_resume_replay(&ctx).await.unwrap(),
        Some(original_permit.clone()),
    );

    standing.set(CreditAdmission::Allowed);
    let (handle, observed) = attempt().await.unwrap();
    assert_eq!(handle, original_permit.runtime);
    assert_eq!(observed, status);
    assert_eq!(adapter.resume_calls.load(Ordering::SeqCst), 1);
    assert!(store.read_revive_receiver_dispatch(&ctx).await.unwrap().is_none());
    standing.set(CreditAdmission::Restricted);
    assert_eq!(
        attempt().await.unwrap_err().to_string(),
        AdapterError::Rejected(
            layer2_core::sandbox::store::SandboxStoreError::CreditRestricted.to_string()
        ).to_string(),
    );
    assert_eq!(adapter.resume_calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        store.read_revive_resume_replay(&ctx).await.unwrap(),
        Some(original_permit),
    );
    standing.set(CreditAdmission::Allowed);
    assert_eq!(
        store
            .confirm_revive_batch_dispatch(&ctx, &reviving, &handle, &status, &"a".repeat(64), &[])
            .await
            .unwrap(),
        Confirmed::Applied(())
    );

    // Recovery of the recorded receiver inspects the existing runtime.
    *adapter.revive_inspection.lock().unwrap() = Some(layer3_adapter::RuntimeInspection {
        observation: layer3_adapter::RuntimeObservation {
            sandbox_id: reviving.id.to_string(),
            generation: ctx.runtime_generation,
            handle: handle.clone(),
            image_sha256: "fixture-image".into(),
            spec_fingerprint: "fixture-spec".into(),
            runtime_contract: layer3_adapter::RUNTIME_CONTRACT_VERSION.to_string(),
            lifecycle: layer3_adapter::RuntimeLifecycle {
                state: "Running".into(),
                reason: None,
            },
        },
        status: Some(status.clone()),
    });
    let before_replay = standing.calls();
    assert_eq!(before_replay.len(), 8);
    standing.set(CreditAdmission::Restricted);
    assert_eq!(attempt().await.unwrap(), (handle, status));
    assert_eq!(standing.calls(), before_replay);
    assert_eq!(adapter.resume_calls.load(Ordering::SeqCst), 1);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn restricted_revive_stops_the_unrecorded_successor_before_publishing_pause() {
    use crate::sandbox::worker::fenced_timeout::RollbackCause;
    use crate::store::FreshRuntimeStanding;
    use cma_core_store::credit_standing::CreditAdmission;
    use layer2_core::sandbox::lifecycle::OpExecPhase;
    use layer2_core::sandbox::store::SandboxEventStore;
    use layer2_core::sandbox::SandboxEventKind;
    use mongodb::bson::{self, doc, Document};

    let (client, name, store) = database().await;
    let store = Arc::new(store);
    let custody =
        Arc::new(MongoSandboxStore::retained_revive_fixture_custody(&client, &name).await);
    let (reviving, ctx) = boxed(|| admit_fixture(&store, &custody)).await;
    let source = reviving.retained_runtime_binding().unwrap();
    let status = replacement_status(&reviving, &ctx);
    let adapter = Arc::new(RetainedRuntimeObservation {
        active_successor: Some(ctx.runtime_generation),
        reopen_runtime: Some(status.clone()),
        expected_resume_image: Some(source.runtime_version.clone()),
        ..Default::default()
    });
    let worker = retained_worker(store.clone(), adapter.clone()).await;
    let effects = retained_effects(&worker, store.clone(), adapter.clone(), custody).await;
    let receiver = Arc::new(RetainedFixtureReceiver {
        store: store.clone(),
    });
    worker
        .install_scoped_operations(store.clone(), SandboxReceiver(receiver), effects)
        .unwrap();

    let (handle, observed) = placed(
        &store,
        &ctx,
        boxed(|| {
            worker.resume_retained_sandbox(
                &store,
                &ctx,
                &reviving,
                &source.runtime_version,
                ctx.runtime_generation,
                None,
            )
        }),
    )
    .await
    .unwrap();
    assert_eq!(observed, status);
    let original = store
        .read_revive_resume_replay(&ctx)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(handle, original.runtime);
    assert!(store
        .read_revive_receiver_dispatch(&ctx)
        .await
        .unwrap()
        .is_none());
    assert_eq!(adapter.resume_calls.load(Ordering::SeqCst), 1);

    let standing = Arc::new(FreshRuntimeStanding::new(CreditAdmission::Restricted));
    store.install_credit_standing(standing.clone()).unwrap();
    let mut sweep = boxed(|| worker.run_due(SystemTime::now()));
    tokio::time::timeout(Duration::from_secs(15), async {
        tokio::select! {
            () = adapter.checking_absence.notified() => {}
            result = &mut sweep => {
                panic!("Revive rollback ended before provider confirmation: {result:?}");
            }
        }
        let current = store.get_sandbox(&reviving.id).await.unwrap().unwrap();
        assert_eq!(current.status, SandboxStatus::Reviving);
        assert_eq!(
            current.operation_lease().unwrap().phase,
            OpExecPhase::FencingRollback
        );
        assert!(current.runtime.is_none());
        let row = client
            .database(&name)
            .collection::<Document>("sandboxes")
            .find_one(doc! { "_id": reviving.id.as_str() })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            row.get("op_rollback_cause"),
            Some(&bson::serialize_to_bson(&RollbackCause::EffectRefused).unwrap()),
        );
        assert!(row.get("op_revive_dispatch").is_none());
        assert_eq!(
            *adapter.fenced_permit.lock().unwrap(),
            Some(original.clone()),
        );
        let absence = adapter.absence_request.lock().unwrap().clone().unwrap();
        assert_eq!(absence.handle, handle);
        assert_eq!(absence.generation, ctx.runtime_generation);
        assert_eq!(adapter.resume_calls.load(Ordering::SeqCst), 1);
        assert_eq!(adapter.suspend_calls(), 1);
        assert_eq!(adapter.reopen_calls(), 0);

        let events = store.sandbox_events(&reviving.id, 0, 64).await.unwrap();
        assert!(!events.iter().any(is_revive_rollback_event));
        adapter.confirm_compute_absence();
        assert_eq!(sweep.await.unwrap(), 1);
    })
    .await
    .expect("Revive must wait for the stopped successor and then publish rollback");

    let paused = store.get_sandbox(&reviving.id).await.unwrap().unwrap();
    assert_eq!(paused.status, SandboxStatus::Paused);
    assert!(paused.runtime.is_none());
    assert_eq!(paused.lifecycle.home, reviving.lifecycle.home);
    let stopped = paused.retained_runtime_binding().unwrap();
    assert_eq!(stopped.runtime_id, source.runtime_id);
    assert_eq!(stopped.runtime_version, source.runtime_version);
    assert_eq!(stopped.provision_generation, Some(ctx.runtime_generation));
    assert!(stopped.boot_id.is_none());
    assert_eq!(
        standing.calls(),
        vec![
            ("preflight", reviving.owner.clone()),
            ("session", reviving.owner),
        ],
    );
    assert_eq!(boxed(|| worker.run_due(SystemTime::now())).await.unwrap(), 0);
    let events = store.sandbox_events(&paused.id, 0, 64).await.unwrap();
    assert_eq!(
        events.iter().filter(|event| is_revive_rollback_event(event)).count(),
        1,
    );
    assert_eq!(adapter.resume_calls.load(Ordering::SeqCst), 1);
    assert_eq!(adapter.suspend_calls(), 1);
    assert_eq!(adapter.reopen_calls(), 0);
    client.database(&name).drop().await.unwrap();

    fn is_revive_rollback_event(event: &layer2_core::sandbox::SandboxEvent) -> bool {
        matches!(
            event.kind,
            SandboxEventKind::StatusChanged {
                from: SandboxStatus::Reviving,
                to: SandboxStatus::Paused,
            }
        )
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn registered_revive_refuses_contradictory_inspection_before_status_read() {
    let (client, name, store) = database().await;
    let store = Arc::new(store);
    let custody =
        Arc::new(MongoSandboxStore::retained_revive_fixture_custody(&client, &name).await);
    let (reviving, ctx) = admit_fixture(&store, &custody).await;
    let source = reviving.retained_runtime_binding().unwrap();
    let handle = RuntimeHandle::new(&source.runtime_id);
    let status = replacement_status(&reviving, &ctx);
    let adapter = Arc::new(RetainedRuntimeObservation {
        reopen_runtime: Some(status.clone()),
        expected_resume_image: Some(source.runtime_version.clone()),
        resume_reply_handle: Some(RuntimeHandle::new("unexpected-resume-runtime")),
        ..Default::default()
    });
    let worker = retained_worker(store.clone(), adapter.clone()).await;
    let attempt = || {
        retained_fixture_scope(
            &store,
            &ctx,
            "fixture-version",
            worker.resume_retained_sandbox(
                &store,
                &ctx,
                &reviving,
                &source.runtime_version,
                ctx.runtime_generation,
                None,
            ),
        )
    };

    // The provider resumed under the durable permit but returned the wrong handle.
    assert_eq!(
        attempt().await.unwrap_err().to_string(),
        AdapterError::Rejected("Op 7 changed the retained runtime handle".into()).to_string(),
    );
    assert_eq!(adapter.resume_calls.load(Ordering::SeqCst), 1);
    assert_eq!(adapter.runtime_status_reads.load(Ordering::SeqCst), 0);
    assert!(store
        .read_revive_resume_replay(&ctx)
        .await
        .unwrap()
        .is_some());

    assert_eq!(
        store
            .confirm_revive_batch_dispatch(&ctx, &reviving, &handle, &status, &"a".repeat(64), &[])
            .await
            .unwrap(),
        Confirmed::Applied(())
    );
    let mut inspection = layer3_adapter::RuntimeInspection {
        observation: layer3_adapter::RuntimeObservation {
            sandbox_id: reviving.id.to_string(),
            generation: source.provision_generation.unwrap(),
            handle: handle.clone(),
            image_sha256: "fixture-image".into(),
            spec_fingerprint: "fixture-spec".into(),
            runtime_contract: layer3_adapter::RUNTIME_CONTRACT_VERSION.to_string(),
            lifecycle: layer3_adapter::RuntimeLifecycle {
                state: "Running".into(),
                reason: None,
            },
        },
        status: Some(status.clone()),
    };
    assert_ne!(inspection.observation.generation, ctx.runtime_generation);
    for inspected_status in [Some(status.clone()), None] {
        inspection.status = inspected_status;
        *adapter.revive_inspection.lock().unwrap() = Some(inspection.clone());
        assert_eq!(
            attempt().await.unwrap_err().to_string(),
            AdapterError::Rejected("retained runtime identity changed".into()).to_string(),
        );
        assert_eq!(adapter.runtime_status_reads.load(Ordering::SeqCst), 0);
    }

    inspection.observation.generation = ctx.runtime_generation;
    inspection.status = Some(status.clone());
    *adapter.revive_inspection.lock().unwrap() = Some(inspection.clone());
    assert_eq!(attempt().await.unwrap(), (handle.clone(), status.clone()));
    assert_eq!(adapter.runtime_status_reads.load(Ordering::SeqCst), 0);

    inspection.status = None;
    *adapter.revive_inspection.lock().unwrap() = Some(inspection);
    assert_eq!(attempt().await.unwrap(), (handle, status));
    assert_eq!(adapter.runtime_status_reads.load(Ordering::SeqCst), 1);
    assert_eq!(adapter.resume_calls.load(Ordering::SeqCst), 1);
    client.database(&name).drop().await.unwrap();
}
