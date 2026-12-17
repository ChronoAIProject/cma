use super::super::reopen_deadline_tests::{
    assert_create_rollback_debts, cancel_pause_after_takeover, debt_inventory,
    disable_commit_failpoint, lose_commit_acknowledgement,
};
use super::*;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, QuiescenceAuthority, QuiescenceEvidence, QuiescenceProof,
    QuiescenceTarget, RollbackCause, TimeoutPersistence,
};
use crate::sandbox::worker::native_create::CreateRollbackReceipt;
use crate::store::sandbox_mongo::{commit_transaction, CommitOutcome};
use crate::store::sandboxes::sandbox_replacement_fields;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{ProvisioningExecution, SandboxHome};
use layer2_core::sandbox_usage_service::SandboxUsageStore;
use layer3_adapter::{HomeVolumePolicy, HomeVolumeReceipt};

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

async fn admit_terminal_fixture(store: &MongoSandboxStore, parent: &Sandbox) -> OperationContext {
    store.install_sandbox_admission_routing_fixture().unwrap();
    crate::store::sandbox_mongo_integration_tests::workspace_admission_tests::seed_fixture_default_profiles(store).await;
    let admission = SandboxAdmission::new(
        parent.clone(),
        SandboxAdmissionName::Allocate(parent.name.clone()),
        1,
        parent.created_at.clone(),
    )
    .unwrap();
    assert!(matches!(
        store.admit_sandbox(admission).await.unwrap(),
        SandboxAdmissionResult::Created(_)
    ));
    let ctx = store
        .read_admitted_sandbox_operation(
            &parent.id,
            layer2_core::sandbox_shard_id(parent.id.as_str()),
        )
        .await
        .unwrap()
        .expect("the admitted Sandbox operation must be readable");
    assert_eq!(ctx.lease.op_kind, MajorOpKind::ProvisionSandbox);
    ctx
}

pub(in crate::store::sandbox_mongo_integration_tests::sandbox_lifecycle_tests) async fn expire_fixture_custody(
    store: &MongoSandboxStore,
    ctx: &OperationContext,
) {
    let result = store
        .sandboxes
        .update_one(
            doc! {
                "_id": ctx.resource_id(),
                "op_lease.op_id": &ctx.lease.op_id,
                "op_lease.op_fence": i64::try_from(ctx.lease.op_fence).unwrap(),
            },
            vec![doc! { "$set": {"op_lease.lease_until_ms": {"$toLong": "$$NOW"}} }],
        )
        .await
        .unwrap();
    assert_eq!(result.matched_count, 1);
}

pub(in crate::store::sandbox_mongo_integration_tests::sandbox_lifecycle_tests) fn quiescence_proof(
    ctx: &OperationContext,
) -> QuiescenceProof {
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
    QuiescenceProof::confirm(ctx, evidence).unwrap()
}

// Seed historical Failed rows for the public read cases. The live rollback
// regression below uses the production create writer for all companion effects.
pub(super) async fn commit_failure(
    store: &MongoSandboxStore,
    in_flight: &'static str,
    ctx: &OperationContext,
    failed: &Sandbox,
    abort_before_commit: bool,
) -> Confirmed<()> {
    let event = SandboxEventKind::Failed {
        failure: failed.failure.clone().unwrap(),
    };
    let phases = store.sandbox_phases(in_flight);
    let write = phases
        .prepare_phase_r(
            ctx,
            quiescence_proof(ctx),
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
    for ambiguous in [false, true] {
        let suffix = uuid::Uuid::new_v4().simple().to_string();
        let app_name = format!("cma-terminal-event-{suffix}");
        let name = format!("cma_terminal_{suffix}");
        let admin = Client::with_uri_str(&uri).await.unwrap().database("admin");
        let mut options = ClientOptions::parse(&uri).await.unwrap();
        options.app_name = Some(app_name.clone());
        let client = Client::with_options(options).unwrap();
        let store = MongoSandboxStore::open(&client, &name).await.unwrap();
        let mut parent = provisioning_sandbox("sbx_terminal_event");
        parent.hydrate_operation_lease(None);
        let execution = ProvisioningExecution {
            command_timeout_seconds: 20,
            total_timeout_seconds: 30,
            clone_depth: 2,
        };
        parent.work = SandboxWorkState::settled(parent.updated_at.clone());
        parent.work.execution = Some(execution);
        let mut home = SandboxHome::reserve(
            &parent.id,
            HomeVolumePolicy {
                mode: Default::default(),
                storage_class: "fixture-storage".into(),
                capacity_gib: 4,
                template_name: "fixture-home".into(),
                template_generation: "fixture-template-generation".into(),
            },
        )
        .unwrap();
        home.bind(HomeVolumeReceipt {
            native_authority: None,
            volume_id: home.request.volume_id.clone(),
            request_sha256: home.request.computed_sha256(),
            storage_reference: "fixture-volume".into(),
            storage_generation: "fixture-volume-generation".into(),
        })
        .unwrap();
        parent.lifecycle.home = Some(Box::new(home));

        let mut stale = admit_terminal_fixture(&store, &parent).await;
        let cause = RollbackCause::EffectRefused;
        let phases = store.sandbox_phases("provisioning");
        assert_eq!(
            phases
                .mark_fencing_rollback(&stale, Some(cause))
                .await
                .unwrap(),
            Confirmed::Applied(cause)
        );
        stale.lease.phase = OpExecPhase::FencingRollback;
        expire_fixture_custody(&store, &stale).await;
        let expired = store
            .read_admitted_sandbox_operation(
                &parent.id,
                layer2_core::sandbox_shard_id(parent.id.as_str()),
            )
            .await
            .unwrap()
            .unwrap();
        let Confirmed::Applied(ctx) = phases
            .claim_expired_operation(&expired, "fixture-successor", expired.owner_epoch + 1)
            .await
            .unwrap()
        else {
            panic!("the successor must acquire the expired rollback lease");
        };
        let observed = store.get_sandbox(&parent.id).await.unwrap().unwrap();
        assert_eq!(observed.operation_lease(), Some(&ctx.lease));
        let events_before = store.sandbox_events(&parent.id, 0, 200).await.unwrap();
        let accounting_before = store.usage(&parent.id).await.unwrap().unwrap();
        let sandbox_filter = doc! {"_id": parent.id.as_str()};
        let owner_filter = doc! {"_id": parent.owner.as_str()};
        let foreign_event = SandboxEvent {
            sandbox_id: parent.id.clone(),
            seq: events_before.last().unwrap().seq + 1,
            kind: SandboxEventKind::Created,
            appended_at: layer2_core::now_rfc3339(),
        };
        let raw_event = crate::store::sandbox_events::event_document(&foreign_event).unwrap();
        let event_filter = doc! {"_id": raw_event.get_str("_id").unwrap()};
        let owner_before = store
            .sandbox_admissions
            .find_one(owner_filter.clone())
            .await
            .unwrap();
        let parent_before = store
            .sandboxes
            .find_one(sandbox_filter.clone())
            .await
            .unwrap();
        let debts = client
            .database(&name)
            .collection::<Document>("outbox_debts");
        let debts_before = debt_inventory(&debts, &ctx).await;
        assert_create_rollback_debts(&debts_before, &ctx, &observed, false);
        let at = &foreign_event.appended_at;
        let rollback = |store: &MongoSandboxStore, ctx: &OperationContext, cause| {
            let store = store.clone();
            let ctx = ctx.clone();
            let at = at.clone();
            let receipt = CreateRollbackReceipt {
                parent: observed.clone(),
                startup: None,
                observed_home: None,
                detached_home: None,
                claim_cleanup: None,
            };
            async move {
                store
                    .commit_create_rollback(&ctx, quiescence_proof(&ctx), cause, receipt, &at)
                    .await
            }
        };
        assert_eq!(
            rollback(&store, &stale, cause).await.unwrap(),
            Confirmed::StaleFence
        );
        assert_eq!(debt_inventory(&debts, &ctx).await, debts_before);

        store.sandbox_events.insert_one(&raw_event).await.unwrap();
        assert_eq!(
            rollback(&store, &ctx, cause).await,
            Err(SandboxStoreError::SequenceConflict)
        );
        assert_eq!(
            store
                .sandboxes
                .find_one(sandbox_filter.clone())
                .await
                .unwrap(),
            parent_before
        );
        assert_eq!(
            store
                .sandbox_admissions
                .find_one(owner_filter.clone())
                .await
                .unwrap(),
            owner_before
        );
        assert_eq!(
            store.usage(&parent.id).await.unwrap(),
            Some(accounting_before)
        );
        assert_eq!(debt_inventory(&debts, &ctx).await, debts_before);
        assert_eq!(
            store.sandbox_events(&parent.id, 0, 200).await.unwrap(),
            events_before
        );
        assert_eq!(
            store
                .sandbox_events
                .find_one(event_filter.clone())
                .await
                .unwrap(),
            Some(raw_event)
        );
        assert_eq!(
            store
                .sandbox_events
                .delete_one(event_filter)
                .await
                .unwrap()
                .deleted_count,
            1
        );

        let failpoint = if ambiguous {
            Some(lose_commit_acknowledgement(&admin, &app_name).await)
        } else {
            None
        };
        let outcome = rollback(&store, &ctx, cause).await;
        if let Some(before) = failpoint {
            assert!(disable_commit_failpoint(&admin).await > before);
        }
        assert_eq!(
            outcome.unwrap(),
            if ambiguous {
                Confirmed::Replayed(())
            } else {
                Confirmed::Applied(())
            }
        );

        let fresh = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
        let persisted = fresh.get_sandbox(&parent.id).await.unwrap().unwrap();
        let events = fresh.sandbox_events(&parent.id, 0, 200).await.unwrap();
        assert!(events.starts_with(&events_before));
        assert_eq!(events.len(), events_before.len() + 1);
        let failure = TypedFailure {
            class: "sandbox_create_refused".into(),
            detail: "Sandbox creation did not complete".into(),
        };
        assert_eq!(persisted.failure.as_ref(), Some(&failure));
        assert_eq!(
            events.last().unwrap().kind,
            SandboxEventKind::Failed { failure }
        );
        assert_eq!(persisted.status, SandboxStatus::Failed);
        assert_eq!(persisted.revision, observed.revision + 1);
        assert_eq!(persisted.runtime, parent.runtime);
        assert_eq!(persisted.lifecycle.home, observed.lifecycle.home);
        assert_eq!(persisted.work.execution, Some(execution));
        assert_eq!(persisted.operation_lease(), Some(&ctx.lease));

        let row = fresh
            .sandboxes
            .find_one(sandbox_filter.clone())
            .await
            .unwrap()
            .unwrap();
        assert!(row.get_bool("owner_slot_released").unwrap());
        let release = row.get_document("owner_slot_release_origin").unwrap();
        assert_eq!(release.get_str("op_id").unwrap(), ctx.lease.op_id);
        assert_eq!(
            release.get_i64("op_fence").unwrap(),
            i64::try_from(ctx.lease.originating_fence()).unwrap()
        );
        let accounting = fresh.usage(&parent.id).await.unwrap().unwrap();
        assert_eq!(accounting.status, "failed");
        assert_eq!(accounting.source_revision, persisted.revision);
        assert_eq!(accounting.source_seq, events.last().unwrap().seq);
        assert!(!accounting.current_allocation().running);
        assert_eq!(accounting.current_allocation().disk_gib, 4);
        let debts_after = debt_inventory(&debts, &ctx).await;
        assert_create_rollback_debts(&debts_after, &ctx, &observed, true);
        let owner_after = fresh
            .sandbox_admissions
            .find_one(owner_filter.clone())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            owner_after.get_i64("fence").unwrap(),
            owner_before.unwrap().get_i64("fence").unwrap() + 1
        );
        assert_eq!(
            rollback(&fresh, &ctx, cause).await.unwrap(),
            Confirmed::Replayed(())
        );
        assert_eq!(
            rollback(&fresh, &ctx, RollbackCause::Deadline)
                .await
                .unwrap(),
            Confirmed::Superseded
        );
        assert_eq!(
            fresh.sandboxes.find_one(sandbox_filter).await.unwrap(),
            Some(row)
        );
        assert_eq!(fresh.usage(&parent.id).await.unwrap(), Some(accounting));
        assert_eq!(debt_inventory(&debts, &ctx).await, debts_after);
        assert_eq!(
            fresh
                .sandbox_admissions
                .find_one(owner_filter)
                .await
                .unwrap(),
            Some(owner_after)
        );
        assert_eq!(
            fresh.sandbox_events(&parent.id, 0, 200).await.unwrap(),
            events
        );
        assert_public_terminal(&router(fresh), &persisted).await;
        client.database(&name).drop().await.unwrap();
    }
    cancel_pause_after_takeover(&uri).await;
}
