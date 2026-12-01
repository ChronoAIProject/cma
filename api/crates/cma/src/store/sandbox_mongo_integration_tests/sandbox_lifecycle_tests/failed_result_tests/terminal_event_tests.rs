use super::*;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, OperationResource, QuiescenceAuthority, QuiescenceEvidence,
    QuiescenceProof, QuiescenceTarget, RollbackCause,
};
use crate::store::sandbox_mongo::{commit_transaction, CommitOutcome};
use crate::store::sandboxes::sandbox_replacement_fields;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::ProvisioningExecution;

pub(super) async fn assert_public_terminal(app: &Router, failed: &Sandbox) {
    let detail = call(app, &failed.id, Method::GET, "owner", StatusCode::OK).await;
    assert_eq!(detail["status"], "failed");
    let path = format!("/api/v1/sandboxes/{}/events", failed.id);
    let full = call_path(app, &path, Method::GET, "owner", StatusCode::OK).await;
    let events = full.as_array().unwrap();
    let mut replayed = None;
    let mut terminal_count = 0;
    for (index, event) in events.iter().enumerate() {
        assert_eq!(event["seq"], index as u64 + 1);
        match event["kind"]["type"].as_str().unwrap() {
            "status_changed" => replayed = Some(event["kind"]["to"].clone()),
            "failed" => {
                replayed = Some(serde_json::json!("failed"));
                terminal_count += 1;
                assert_eq!(
                    event["kind"]["failure"],
                    serde_json::to_value(&failed.failure).unwrap()
                );
                for field in ["class", "detail"] {
                    assert_eq!(event["kind"]["failure"][field], detail["failure"][field]);
                }
                assert_eq!(event["appended_at"], failed.updated_at);
            }
            _ => {}
        }
    }
    assert_eq!(terminal_count, 1);
    assert_eq!(replayed.as_ref(), Some(&detail["status"]));
    let mut pages = Vec::new();
    let mut after = 0;
    loop {
        let page = call_path(
            app,
            &format!("{path}?after={after}&limit=1"),
            Method::GET,
            "owner",
            StatusCode::OK,
        )
        .await;
        let page = page.as_array().unwrap();
        if page.is_empty() {
            break;
        }
        assert_eq!(page.len(), 1);
        after = page[0]["seq"].as_u64().unwrap();
        pages.extend(page.clone());
    }
    assert_eq!(&pages, events);
    call_path(app, &path, Method::GET, "other", StatusCode::NOT_FOUND).await;
}

fn failure_context(parent: &Sandbox, operation: MajorOpKind) -> OperationContext {
    let now = mongodb::bson::DateTime::now().timestamp_millis();
    let predecessor = ActiveOpLease::successor(
        None,
        "fixture-sandbox-failure".into(),
        operation,
        "fixture-predecessor".into(),
        now - 5_000,
    )
    .unwrap();
    let mut lease = predecessor
        .take_over("fixture-authority".into(), now)
        .unwrap();
    lease.phase = OpExecPhase::FencingRollback;
    let quiescence_target = match parent.runtime.as_ref() {
        Some(runtime) => QuiescenceTarget::RetainedRuntime {
            runtime_id: runtime.runtime_id.clone(),
            boot_id: runtime.boot_id.clone().unwrap(),
            home_identity: parent
                .lifecycle
                .home
                .as_ref()
                .unwrap()
                .attachment()
                .unwrap()
                .identity()
                .unwrap(),
        },
        None => QuiescenceTarget::Allocation {
            allocation_id: lease
                .effect_keys(parent.id.as_str())
                .supervisor_operation_key("allocate")
                .to_string(),
            claim: None,
            controller: None,
        },
    };
    OperationContext {
        sandbox_id: parent.id.clone(),
        resource: OperationResource::Sandbox,
        lease,
        owner_epoch: 1,
        runtime_generation: 1,
        attempt: 0,
        quiescence_target,
    }
}

async fn seed_failure_fence(store: &MongoSandboxStore, ctx: &OperationContext) {
    let result = store.sandboxes.update_one(doc! {"_id":ctx.resource_id()}, doc! {"$set": {
        "shard_id": i32::from(layer2_core::sandbox_shard_id(ctx.sandbox_id.as_str())),
        "op_lease": mongodb::bson::serialize_to_document(&ctx.lease).unwrap(),
        "owner_epoch": i64::try_from(ctx.owner_epoch).unwrap(),
        "runtime_generation": i64::try_from(ctx.runtime_generation).unwrap(),
        "op_quiescence_target": mongodb::bson::serialize_to_bson(&ctx.quiescence_target).unwrap(),
        "op_rollback_cause": mongodb::bson::serialize_to_bson(&RollbackCause::EffectRefused).unwrap(),
    }}).await.unwrap();
    assert_eq!(result.modified_count, 1);
}

async fn commit_failure(
    store: &MongoSandboxStore,
    in_flight: &'static str,
    ctx: &OperationContext,
    failed: &Sandbox,
    abort_before_commit: bool,
) -> Confirmed<()> {
    let authority = QuiescenceAuthority {
        action_key: ctx.quiescence_key().to_string(),
        runtime_generation: ctx.runtime_generation,
        owner_member: ctx.lease.owner_member.clone(),
        owner_epoch: ctx.owner_epoch,
    };
    let evidence = match &ctx.quiescence_target {
        QuiescenceTarget::Allocation { .. } => QuiescenceEvidence::Allocation {
            authority,
            target: ctx.quiescence_target.clone(),
            late_requests_fenced: true,
            inventory_complete: true,
            surviving_pods: 0,
        },
        QuiescenceTarget::RetainedRuntime {
            runtime_id,
            boot_id,
            home_identity,
        } => QuiescenceEvidence::RetainedRuntime {
            authority,
            runtime_id: runtime_id.clone(),
            boot_id: boot_id.clone(),
            home_identity: home_identity.clone(),
            suspend_dispatch_closed: true,
            original_runtime_ready: true,
        },
        QuiescenceTarget::AgentSlot { .. } => unreachable!("Sandbox failure has no Agent slot"),
    };
    let proof = QuiescenceProof::confirm(ctx, evidence).unwrap();
    let event = SandboxEventKind::Failed {
        failure: failed.failure.clone().unwrap(),
    };
    let phases = store.sandbox_phases(in_flight);
    let write = phases
        .prepare_phase_r(
            ctx,
            proof,
            RollbackCause::EffectRefused,
            doc! {"$set": sandbox_replacement_fields(failed).unwrap()},
            doc! {
                "event": mongodb::bson::serialize_to_bson(&event).unwrap(),
                "at": &failed.updated_at,
            },
        )
        .unwrap();
    let mut session = store.client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    let result = phases
        .publish_terminal_in_session(&write, &mut session)
        .await
        .unwrap();
    if result != Confirmed::Applied(()) {
        session.abort_transaction().await.unwrap();
        return result;
    }
    let appended = crate::store::sandbox_events::append_in_transaction(
        store,
        &mut session,
        &ctx.sandbox_id,
        failed.updated_at.clone(),
        event,
    )
    .await;
    assert!(
        appended.is_ok(),
        "terminal publication must append its event"
    );

    if abort_before_commit {
        session.abort_transaction().await.unwrap();
        return result;
    }
    match commit_transaction(&mut session).await {
        CommitOutcome::Committed => Confirmed::Applied(()),
        CommitOutcome::Unknown(error) => phases
            .confirm_terminal_commit(&session, &write, error)
            .await
            .unwrap(),
        CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => {
            panic!("terminal write failed: {error}")
        }
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn terminal_failure_is_atomic_replayable_and_not_duplicated_after_ambiguous_commit() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    for initial in [true, false] {
        let suffix = uuid::Uuid::new_v4().simple().to_string();
        let app_name = format!("cma-terminal-event-{suffix}");
        let name = format!("cma_terminal_{suffix}");
        let admin = Client::with_uri_str(&uri).await.unwrap();
        let mut options = ClientOptions::parse(&uri).await.unwrap();
        options.app_name = Some(app_name.clone());
        let client = Client::with_options(options).unwrap();
        let store = MongoSandboxStore::open(&client, &name).await.unwrap();
        let (mut parent, status, operation) = if initial {
            (
                provisioning_sandbox("sbx_terminal_event"),
                "provisioning",
                MajorOpKind::ProvisionSandbox,
            )
        } else {
            let mut parent = sandbox("sbx_terminal_event");
            let home =
                crate::store::sandbox_mongo_integration_tests::native_home_fixture::native_home(
                    &parent.id,
                );
            let image = home
                .native_pool
                .as_ref()
                .unwrap()
                .request
                .pool
                .spec
                .image
                .uri
                .clone();
            parent.lifecycle.home = Some(Box::new(home));
            parent.lifecycle.runtime_generation_high_water = 1;
            parent.runtime = Some(layer2_core::sandbox::RuntimeBinding {
                runtime_id: "agent-sandbox:member:sandbox-uid".into(),
                runtime_version: image,
                provision_generation: Some(1),
                boot_id: Some("a".repeat(32)),
                bound_at: NOW.into(),
            });
            (parent, "pausing", MajorOpKind::PauseSandbox)
        };
        let execution = ProvisioningExecution {
            command_timeout_seconds: 20,
            total_timeout_seconds: 30,
            clone_depth: 2,
        };
        parent.work = SandboxWorkState::settled(parent.updated_at.clone());
        parent.work.execution = Some(execution);
        store.create_sandbox(parent.clone()).await.unwrap();
        if !initial {
            store
                .schedule_sandbox_lifecycle(SandboxLifecycleCommand::pause(
                    parent.id.clone(),
                    parent.owner.clone(),
                    MINUTE.into(),
                    None,
                ))
                .await
                .unwrap();
        }
        let ctx = failure_context(&parent, operation);
        seed_failure_fence(&store, &ctx).await;
        let observed = store.get_sandbox(&parent.id).await.unwrap().unwrap();
        let events_before = store.sandbox_events(&parent.id, 0, 200).await.unwrap();
        let timestamp = layer2_core::now_rfc3339();
        let mut failed = observed.clone();
        failed.lifecycle.operation = None;
        failed.lifecycle.home_recovery = None;
        let failure = TypedFailure {
            class: "terminal_validation".into(),
            detail: "fixture terminal failure".into(),
        };
        failed
            .transition(SandboxStatus::Failed, timestamp, Some(failure))
            .unwrap();
        let mut stale = ctx.clone();
        stale.lease.op_fence -= 1;
        assert_eq!(
            commit_failure(&store, status, &stale, &failed, false).await,
            Confirmed::StaleFence
        );
        assert_eq!(
            commit_failure(&store, status, &ctx, &failed, true).await,
            Confirmed::Applied(())
        );
        assert_eq!(store.get_sandbox(&parent.id).await.unwrap(), Some(observed));
        assert_eq!(
            store.sandbox_events(&parent.id, 0, 200).await.unwrap(),
            events_before
        );

        let admin = admin.database("admin");
        admin
            .run_command(doc! {
                "configureFailPoint": "failCommand", "mode": {"times":5_i32},
                "data": {"failCommands":["commitTransaction"], "appName":&app_name,
                    "writeConcernError":{"code":50_i32,"codeName":"MaxTimeMSExpired",
                    "errmsg":"injected ambiguous terminal commit"}},
            })
            .await
            .unwrap();
        let uncertain = commit_failure(&store, status, &ctx, &failed, false).await;
        admin
            .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
            .await
            .unwrap();
        assert_eq!(uncertain, Confirmed::Replayed(()));

        let fresh = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
        let persisted = fresh.get_sandbox(&parent.id).await.unwrap().unwrap();
        let events = fresh.sandbox_events(&parent.id, 0, 200).await.unwrap();
        assert_eq!(events.len(), events_before.len() + 1);
        assert!(events.starts_with(&events_before));
        assert_eq!(persisted, failed);
        assert_eq!(persisted.runtime, parent.runtime);
        assert_eq!(persisted.lifecycle.home, parent.lifecycle.home);
        assert_eq!(persisted.work.execution, Some(execution));
        assert_eq!(persisted.operation_lease(), Some(&ctx.lease));
        assert_eq!(
            commit_failure(&fresh, status, &ctx, &failed, false).await,
            Confirmed::Replayed(())
        );
        let mut altered = failed.clone();
        altered.failure.as_mut().unwrap().detail = "different terminal result".into();
        assert_eq!(
            commit_failure(&fresh, status, &ctx, &altered, false).await,
            Confirmed::Superseded
        );
        assert_eq!(
            fresh.get_sandbox(&parent.id).await.unwrap(),
            Some(persisted)
        );
        assert_eq!(
            fresh.sandbox_events(&parent.id, 0, 200).await.unwrap(),
            events
        );
        assert_public_terminal(&router(fresh), &failed).await;
        client.database(&name).drop().await.unwrap();
    }
}
