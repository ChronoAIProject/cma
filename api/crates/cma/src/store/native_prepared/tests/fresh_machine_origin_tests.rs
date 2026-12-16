use super::*;
use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
use crate::store::sandboxes::sandbox_replacement_fields;
use cma_am_mongo_primitives::guarded::{transition_with_fence, TransitionOutcome};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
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
    // Create admission places each new Sandbox with the serving member.
    store.install_sandbox_admission_routing_fixture().unwrap();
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
        let now = mongodb::bson::DateTime::now().timestamp_millis();
        let origin_kind = if prepared {
            MajorOpKind::ClaimPreparedSandbox
        } else {
            MajorOpKind::ProvisionSandbox
        };
        let create_id = format!("create:{}", sandbox.id);
        let admitted = ActiveOpLease::successor(
            None,
            create_id,
            origin_kind,
            "first-worker".into(),
            if enabled { now - 6_000 } else { now },
        )
        .unwrap();
        sandbox.revision += 1;
        seed_create_snapshot(&store, &mut sandbox, &admitted).await;
        let active_lease = if enabled {
            assert_eq!(
                publish_activation(&store, &sandbox, &admitted).await,
                Err(SandboxStoreError::Conflict)
            );
            let successor = admitted
                .take_over("replacement-worker".into(), now)
                .unwrap();
            assert_eq!(successor.op_id, admitted.op_id);
            assert_eq!(successor.deadline_at_ms, admitted.deadline_at_ms);
            assert_eq!(successor.op_fence, admitted.op_fence + 1);
            seed_create_snapshot(&store, &mut sandbox, &successor).await;
            assert_eq!(
                publish_activation(&store, &sandbox, &admitted).await,
                Err(SandboxStoreError::Conflict)
            );
            // Renewal extends the same custody after the receipt's snapshot,
            // at Phase C entry, and again before the activation transaction.
            let entered = successor.renew(now + 1_000).unwrap();
            let stored = if ambiguous_commit {
                entered.clone()
            } else {
                entered.renew(now + 2_000).unwrap()
            };
            seed_create_snapshot(&store, &mut sandbox, &stored).await;
            let mut behind = sandbox.clone();
            behind.hydrate_operation_lease(Some(entered.clone()));
            assert_eq!(
                publish_activation(&store, &behind, &successor).await,
                Err(SandboxStoreError::Conflict),
                "custody never renews backward"
            );
            sandbox.hydrate_operation_lease(Some(successor));
            entered
        } else {
            admitted
        };
        let committed = if enabled && ambiguous_commit {
            commit_without_ack(&client, name, &store, &sandbox, &active_lease).await
        } else {
            publish_activation(&store, &sandbox, &active_lease).await
        };
        let committed = committed.unwrap();
        assert_eq!(
            publish_activation(&store, &sandbox, &active_lease).await,
            Err(SandboxStoreError::Conflict)
        );
        assert_eq!(committed.operation_lease(), Some(&active_lease));
        let events = store.sandbox_events(&sandbox.id, 0, 10).await.unwrap();
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(
                    event.kind,
                    SandboxEventKind::StatusChanged {
                        from: SandboxStatus::Provisioning,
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
            SandboxRuntimeUpdateService::with_released(Arc::new(store.clone()), released.clone());
        assert_eq!(
            updates.latest_version_for(&activated).as_deref(),
            Some(if enabled {
                latest_machine.as_str()
            } else {
                agent_image.as_str()
            })
        );
        assert!(!updates.can_update_to(&activated, &latest_machine));
        assert!(activated.runtime_update_request().is_none());
        assert!(activated.pending_followup_update().is_none());
        assert!(store
            .managed_runtime_for_release(&activated, &released.snapshot())
            .is_none());
        assert!(activated.runtime_update_request().is_none());
    }

    database.drop().await.unwrap();
}

async fn seed_create_snapshot(
    store: &MongoSandboxStore,
    sandbox: &mut Sandbox,
    lease: &ActiveOpLease,
) {
    sandbox.hydrate_operation_lease(Some(lease.clone()));
    let mut fields = sandbox_replacement_fields(sandbox).unwrap();
    fields.insert(
        "op_lease",
        mongodb::bson::serialize_to_document(lease).unwrap(),
    );
    let seeded = store
        .sandboxes
        .update_one(
            doc! {"_id": sandbox.id.as_str(), "status": "provisioning"},
            doc! {"$set": fields},
        )
        .await
        .unwrap();
    assert_eq!(seeded.matched_count, 1);
}

// B2 performs the guarded transition immediately before calling the same-session
// origin handoff. Exercise the handoff under that write and event boundary.
async fn publish_activation(
    store: &MongoSandboxStore,
    current: &Sandbox,
    lease: &ActiveOpLease,
) -> Result<Sandbox, SandboxStoreError> {
    let unavailable =
        |error: mongodb::error::Error| SandboxStoreError::Unavailable(error.to_string());
    let mut session = store.client.start_session().await.map_err(unavailable)?;
    start_transaction(&mut session).await.map_err(unavailable)?;
    let at = layer2_core::now_rfc3339();
    let mut next = current.clone();
    next.status = SandboxStatus::Active;
    next.revision += 1;
    next.updated_at.clone_from(&at);
    let fields = sandbox_replacement_fields(&next)?;
    let staged = transition_with_fence(
        &store.sandboxes,
        &mut session,
        next.id.as_str(),
        lease.op_fence,
        "provisioning",
        doc! {"$set": fields},
    )
    .await
    .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    let qualify = match staged {
        TransitionOutcome::Applied => {
            crate::store::fresh_machine_origin::activate(store, current, &next, lease, &mut session)
                .await
                .map_err(event_error)
        }
        _ => Err(SandboxStoreError::Conflict),
    };
    let next = match qualify {
        Ok(qualified) => qualified.unwrap_or(next),
        Err(error) => {
            session.abort_transaction().await.map_err(unavailable)?;
            return Err(error);
        }
    };
    let event = crate::store::sandbox_events::append_and_meter(
        store,
        &mut session,
        &next.id,
        at,
        SandboxEventKind::StatusChanged {
            from: SandboxStatus::Provisioning,
            to: SandboxStatus::Active,
        },
        crate::store::sandbox_events::Metering::Unchanged,
    )
    .await
    .map_err(event_error)?;
    match commit_transaction(&mut session).await {
        CommitOutcome::Committed => Ok(next),
        CommitOutcome::Unknown(error) => {
            // Wait, as production does, for the majority snapshot to reach
            // the committing session before reading its outcome.
            let revision = i64::try_from(next.revision).unwrap();
            store
                .read_sandbox_operation_commit(
                    &session,
                    doc! {"_id": next.id.as_str(), "revision": revision},
                    error.clone(),
                )
                .await?;
            let parent = store.get_sandbox(&next.id).await?;
            let events = store.sandbox_events(&next.id, event.seq - 1, 1).await?;
            if parent.as_ref() == Some(&next) && events.as_slice() == [event] {
                Ok(next)
            } else {
                Err(unavailable(error))
            }
        }
        CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => Err(unavailable(error)),
    }
}

fn event_error(error: crate::store::sandbox_events::TransactionEventError) -> SandboxStoreError {
    match error {
        crate::store::sandbox_events::TransactionEventError::Domain(error) => error,
        crate::store::sandbox_events::TransactionEventError::Driver(error) => {
            SandboxStoreError::Unavailable(error.to_string())
        }
    }
}

async fn commit_without_ack(
    client: &mongodb::Client,
    app_name: &str,
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
    lease: &ActiveOpLease,
) -> Result<Sandbox, SandboxStoreError> {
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
    let result = publish_activation(store, sandbox, lease).await;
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
