use super::*;
use layer3_adapter::{PinnedReleasedRuntime, ReleasedRuntimeSource};
use mongodb::options::ClientOptions;
use std::sync::Arc;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn first_machine_activation_records_origin_without_authorizing_updates() {
    let (client, name, store) = database().await;
    first_machine_activations(client, &name, store, false).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn first_machine_activation_reconciles_a_lost_commit_acknowledgement() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let name = format!("cma_machine_activation_{}", uuid::Uuid::new_v4().simple());
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(name.clone());
    let client = mongodb::Client::with_options(options).unwrap();
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    first_machine_activations(client, &name, store, true).await;
}

async fn first_machine_activations(
    client: mongodb::Client,
    name: &str,
    mut store: MongoSandboxStore,
    ambiguous_commit: bool,
) {
    let database = client.database(name);
    let machine = machine_tests::machine_plan();
    let agent_image = plan().warm.runtime_version;
    store = store
        .with_managed_runtime_version(agent_image.clone())
        .with_machine_runtime_version(Some(machine.warm.runtime_version.clone()));
    store.runtime_image_origin_enabled = true;
    store.fresh_machine_image_origin_enabled = true;
    let mut operations = crate::store::MongoAgentLifecycleStore::open(&database)
        .await
        .unwrap();

    for (key, enabled, prepared) in [
        ("old", false, false),
        ("cold", true, false),
        ("prepared", true, true),
    ] {
        operations.fresh_machine_image_origin_enabled = enabled;
        let owner = SubjectId::new(key);
        let input = lifecycle_input(&machine);
        let (mut profile, mut workspace) = actual_profiles(&machine);
        workspace.id =
            private_workspace_profile_id(&owner, &format!("agent-manager:{key}:workspace"))
                .unwrap();
        profile.id =
            private_sandbox_profile_id(&owner, &format!("agent-manager:{key}:sandbox")).unwrap();
        profile.content = crate::agent_lifecycle::canary_sandbox_content(
            &input,
            WorkspaceProfileRef::new(workspace.id.clone(), workspace.revision),
        )
        .unwrap();
        profile.digest = content_digest(&profile.content).unwrap();
        let crate::store::CreateResult::Created(operation_id) =
            operations.create(&owner, key, input).await.unwrap()
        else {
            panic!("expected a new lifecycle operation");
        };
        let lifecycle = operations.claim(&operation_id).await.unwrap().unwrap();
        let lease = lifecycle.lease().unwrap();
        let exact_plan = NativePreparedPlan::new(
            profile.content.clone(),
            workspace.content.clone(),
            machine.warm.workspaces[0].agents[0].content.clone(),
            profile.content.integration_connection_services(),
            machine.warm.runtime_version.clone(),
            machine.warm.execution,
            machine.home_policy.clone(),
        )
        .unwrap();
        let prepared_home = if prepared {
            store
                .reconcile_native_prepared_class(Some(&exact_plan), 1, NOW, true)
                .await
                .unwrap();
            Some(machine_tests::ready_machine(&store).await.payload)
        } else {
            None
        };
        let mut request = sandbox_admission_with_profiles(
            &store,
            &exact_plan,
            key,
            key,
            operation_id,
            (profile, workspace),
        )
        .await
        .with_lifecycle_lease(&lease.token);
        request.sandbox.id = layer2_core::SandboxId::generate();
        let request = SandboxAdmission::new(
            request.sandbox,
            request.name,
            request.live_limit,
            request.event_at,
        )
        .unwrap()
        .with_lifecycle_lease(&lease.token);
        let SandboxAdmissionResult::Created(mut sandbox) =
            admit_at(&store, request, NOW).await.unwrap()
        else {
            panic!("expected a new Sandbox");
        };
        if let Some(prepared_home) = prepared_home {
            assert_eq!(sandbox.id, prepared_home.id);
            assert_eq!(sandbox.runtime, prepared_home.runtime);
        } else {
            assert!(sandbox.runtime.is_none());
            let mut warm = WarmSandbox::new(machine.warm.clone(), NOW.into()).unwrap();
            warm.id = sandbox.id.clone();
            let provisioned = ready(Record {
                payload: warm,
                plan: machine.clone(),
                ownership: None,
            });
            sandbox.runtime = provisioned.payload.runtime;
            sandbox.lifecycle.home = provisioned.payload.home;
        }
        assert!(sandbox.lifecycle.runtime_image_origin.is_none());
        operations
            .mark_sandbox(&lease, sandbox.id.as_str())
            .await
            .unwrap();
        let original_image = sandbox.profile.content.runtime_image.clone();
        let original_home = sandbox.lifecycle.home.clone();
        let expected_revision = sandbox.revision;
        sandbox
            .transition(SandboxStatus::Installing, NOW.into(), None)
            .unwrap();
        sandbox.lifecycle.runtime_generation_high_water = 1;
        sandbox.credential.key_generation = 1;
        sandbox.credential.delivered = true;
        sandbox.credential.current = Some(SandboxCredentialAuthority {
            generation: 1,
            provider_key_id: "fixture-provider-receipt".into(),
            provider_state_version: 1,
            issued_at: NOW.into(),
            expires_at: EXPIRED.into(),
            grant_fingerprint: "a".repeat(64),
        });
        sandbox.work.schedule(SandboxWorkStep::Activate, NOW.into());
        sandbox
            .work
            .claim("first-worker".into(), NOW, LATER.into())
            .unwrap();
        store
            .commit(SandboxTransaction::SaveSandboxAndAppend {
                command_revival: None,
                released_runtime: None,
                expected_revision,
                sandbox: Box::new(sandbox.clone()),
                event_at: NOW.into(),
                event: SandboxEventKind::StatusChanged {
                    from: SandboxStatus::Provisioning,
                    to: SandboxStatus::Installing,
                },
            })
            .await
            .unwrap();
        let mut transaction = activation(&sandbox, NOW);
        if enabled {
            assert!(matches!(
                store.commit(activation(&sandbox, LATER)).await,
                Err(SandboxStoreError::Conflict)
            ));
            let at = layer2_core::now_rfc3339();
            let claimed = store
                .claim_sandbox_work(
                    &sandbox.id,
                    "replacement-worker",
                    at.clone(),
                    lease_deadline(),
                )
                .await
                .unwrap()
                .unwrap();
            assert!(matches!(
                store.commit(transaction).await,
                Err(SandboxStoreError::Conflict)
            ));
            transaction = activation(&claimed, &at);
        }
        let result = if enabled && ambiguous_commit {
            commit_without_ack(&client, name, &store, transaction.clone()).await
        } else {
            store.commit(transaction.clone()).await
        };
        result.unwrap();
        assert!(matches!(
            store.commit(transaction).await,
            Err(SandboxStoreError::Conflict)
        ));
        let events = store.sandbox_events(&sandbox.id, 0, 10).await.unwrap();
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(
                    event.kind,
                    SandboxEventKind::StatusChanged {
                        from: SandboxStatus::Installing,
                        to: SandboxStatus::Active
                    }
                ))
                .count(),
            1
        );
        let activated = store.get_sandbox(&sandbox.id).await.unwrap().unwrap();
        assert_eq!(activated.profile.content.runtime_image, original_image);
        assert_eq!(activated.lifecycle.home, original_home);
        assert_eq!(
            activated.lifecycle.runtime_image_origin,
            enabled.then_some(SandboxRuntimeImageOrigin::ManagedMachine)
        );
        let latest_machine = format!("registry.example/omarchy@sha256:{}", "d".repeat(64));
        let released = Arc::new(PinnedReleasedRuntime::new(
            agent_image.clone(),
            Some(latest_machine.clone()),
        ));
        let updates =
            SandboxRuntimeUpdateService::with_released(Arc::new(store.clone()), released.clone())
                .with_automatic_policy(Arc::new(SandboxPolicy::default()));
        assert_eq!(
            updates.latest_version_for(&activated).as_deref(),
            Some(if enabled {
                latest_machine.as_str()
            } else {
                agent_image.as_str()
            })
        );
        assert!(!updates.can_update_to(&activated, &latest_machine));
        assert!(updates
            .automatic_eligibility(&activated, &latest_machine)
            .await
            .unwrap()
            .is_err());
        assert!(store
            .managed_runtime_for_release(&activated, &released.snapshot())
            .is_none());
        assert!(activated.runtime_update_request().is_none());
    }

    database.drop().await.unwrap();
}

fn activation(sandbox: &Sandbox, at: &str) -> SandboxTransaction {
    let mut next = sandbox.clone();
    let lease = sandbox.work.lease.as_ref().unwrap();
    let step = if next.credential.source.is_managed() {
        SandboxWorkStep::WaitForCredentialRotation
    } else {
        SandboxWorkStep::None
    };
    next.work
        .advance(&lease.holder, lease.fence, step, at.into())
        .unwrap();
    next.transition(SandboxStatus::Active, at.into(), None)
        .unwrap();
    SandboxTransaction::SaveSandboxAndAppend {
        command_revival: None,
        released_runtime: None,
        expected_revision: sandbox.revision,
        sandbox: Box::new(next),
        event_at: at.into(),
        event: SandboxEventKind::StatusChanged {
            from: SandboxStatus::Installing,
            to: SandboxStatus::Active,
        },
    }
}

async fn commit_without_ack(
    client: &mongodb::Client,
    app_name: &str,
    store: &MongoSandboxStore,
    transaction: SandboxTransaction,
) -> Result<(), SandboxStoreError> {
    let admin = client.database("admin");
    admin
        .run_command(doc! {
            "configureFailPoint": "failCommand",
            "mode": { "times": 5_i32 },
            "data": {
                "failCommands": ["commitTransaction"],
                "appName": app_name,
                "writeConcernError": {
                    "code": 50_i32,
                    "codeName": "MaxTimeMSExpired",
                    "errmsg": "injected ambiguous first activation",
                },
            },
        })
        .await
        .unwrap();
    let result = store.commit(transaction).await;
    let disabled = admin
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
    assert!(
        disabled
            .get_i64("count")
            .or_else(|_| disabled.get_i32("count").map(i64::from))
            .unwrap()
            >= 5,
        "commit fault must be exercised"
    );
    result
}
