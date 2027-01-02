use super::*;
use crate::outbox::home::{tests::settle_claimed_home, HomeReleaseFailure};
use crate::sandbox::native_retire::{
    first_message_retirement_cases, RetireRequest, RetireTarget, RetirementOutcome,
    RetirementPublication,
};
use crate::sandbox::worker_tests::native_suspension_tests::retirement_case6::faults::RecordingRetirementProvider;
use crate::sandbox::worker_tests::native_suspension_tests::retirement_tests::assert_seal_rollback;
use crate::store::outbox_debts::{
    AttemptError, AttemptResult, ClaimOutcome, DebtPayload, WriteDisposition,
};
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::store::{SandboxEventStore, SandboxStore, WorktreeStore};
use layer2_core::sandbox::{
    FirstMessageRecord, SandboxEventKind, TypedFailure, WorkspaceStatus, WorktreeStatus,
};
use layer2_core::{sandbox_shard_id, CompensationDebtKind, OutboxStatus};
use mongodb::bson::{doc, DateTime, Document};
use mongodb::Client;

#[derive(Clone, Copy, Debug)]
enum Boundary {
    OtherOwner,
    Starting,
    NextPage,
    PendingCredential,
    ReplacedUid,
    UnknownDelete,
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn failed_child_retirement_requires_credentials_and_exact_provider_finality() {
    for boundary in [
        Boundary::OtherOwner,
        Boundary::Starting,
        Boundary::NextPage,
        Boundary::PendingCredential,
        Boundary::ReplacedUid,
        Boundary::UnknownDelete,
    ] {
        Box::pin(exercise(boundary, None)).await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retried_and_in_flight_startup_commands_stay_interrupted_on_retirement_replay() {
    let at = "2026-11-01T00:00:00Z";
    let first = FirstMessageRecord::new("startup", "Synthetic first prompt.", at).unwrap();
    for first in first_message_retirement_cases(first, at) {
        Box::pin(exercise(Boundary::Starting, Some(first))).await;
    }
}

async fn exercise(boundary: Boundary, first_message: Option<FirstMessageRecord>) {
    let create = FencedNativeFixture::new().await;
    let created = create.create_with_empty_bootstrap_roster().await;
    let mut parent = create
        .drive(&created.id, SandboxStatus::Active, &runtime_image())
        .await;
    create.finish().await;
    let now = SystemTime::now();
    let native = fixture::NativeFixture::new(&mut parent).await;
    let attachment = parent
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap();
    let runtime_reads = native.transport.responses.load(Ordering::SeqCst);
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI")
        .expect("CHRONO_TEST_MONGODB_URI must point at a disposable replica set");
    let client = Client::with_uri_str(uri).await.unwrap();
    let database = client.database(&format!(
        "b5_failed_child_{}",
        uuid::Uuid::new_v4().simple()
    ));
    let store = MongoSandboxStore::open(&client, database.name())
        .await
        .unwrap();
    let now_ms = DateTime::now().timestamp_millis();
    parent.revision = 1;
    store.create_sandbox(parent.clone()).await.unwrap();
    if parent.credential.source.is_managed() {
        database
            .collection::<Document>("sandbox_credential_issuance")
            .insert_one(doc! {
                "_id": parent.id.as_str(),
                "document_schema_version": 1_i64,
                "record": {
                    "operation_id": "mint_00000000-0000-4000-8000-000000000024",
                    "sandbox_id": parent.id.as_str(),
                    "owner": parent.owner.as_str(),
                    "generation": 1_i64,
                    "identity": {
                        "kind": "prepared",
                        "provider_identity": "a".repeat(64),
                        "request_digest": "b".repeat(64),
                    },
                    "original_holder": "test-manager",
                    "original_fence": 1_i64,
                    "created_at": rfc3339_at(now),
                    "next_check_at": rfc3339_at(now),
                    "state": "accepted",
                }
            })
            .await
            .unwrap();
    }
    let (mut child, old_fence) = seed_children(&store, &parent, now, boundary).await;
    let mut startup = None;
    if old_fence.is_some() {
        let mut before = child.clone();
        before.status = AgentStatus::Ready;
        before.work.lease = None;
        before.work.attempts = 0;
        before.work.ready_at = rfc3339_at(now);
        before.hydrate_operation_lease(None);
        store.seed_b5_claimed_start(&before).await;
        // Admission compares the stored parent custody and Agent revision.
        let stored_parent = store.get_sandbox(&parent.id).await.unwrap().unwrap();
        let stored_agent = store.get_agent(&before.id).await.unwrap().unwrap();
        let command = store
            .seed_b5_startup_command(&stored_parent, &stored_agent)
            .await;
        child.conversation.first_message.clone_from(&first_message);
        let operation_fence = store.seed_b5_claimed_start(&child).await;
        startup = Some((command.receipt.envelope.command_id, operation_fence));
    }

    let foreign = layer2_core::SubjectId::new("foreign-owner");
    let request = RetireRequest {
        sandbox_id: &parent.id,
        owner: if matches!(boundary, Boundary::OtherOwner) {
            &foreign
        } else {
            &parent.owner
        },
        op_id: "test-retirement",
        member: "test-manager",
        now_ms,
    };
    if matches!(boundary, Boundary::Starting) && first_message.is_none() {
        assert_seal_rollback(&database, &store, &parent, &request).await;
    }
    let result = store.seal_retirement(&request).await;
    let sandboxes = database.collection::<Document>("sandboxes");
    let filter = doc! { "_id": parent.id.as_str() };
    let row = sandboxes.find_one(filter.clone()).await.unwrap().unwrap();
    assert_eq!(
        native.transport.responses.load(Ordering::SeqCst),
        runtime_reads
    );
    assert!(deletions(&native).is_empty());
    if matches!(boundary, Boundary::OtherOwner) {
        assert_eq!(
            result.unwrap_err(),
            layer2_core::sandbox::store::SandboxStoreError::NotFound
        );
        assert_eq!(row.get_str("status").unwrap(), "active");
        assert!(row.get_document("retirement_seal").is_err());
        database.drop().await.unwrap();
        return;
    }

    let RetirementOutcome::Sealed(receipt) = result.unwrap() else {
        panic!("expected a fresh retirement seal");
    };
    assert_eq!(row.get_str("status").unwrap(), "retiring");
    assert!(row.get_bool("owner_slot_released").unwrap());
    let workspace = store
        .get_workspace(&child.workspace_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(workspace.status, WorkspaceStatus::Removed);
    assert!(workspace.removed_at.is_some());
    assert_eq!(
        store
            .get_worktree(&child.worktree_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        WorktreeStatus::Removed
    );
    let events = store.sandbox_events(&parent.id, 0, 100).await.unwrap();
    assert!(events.iter().any(|event| matches!(
        &event.kind, SandboxEventKind::AgentDeleted { agent_id } if agent_id == &child.id
    )));
    assert!(events.iter().any(|event| matches!(
        &event.kind, SandboxEventKind::WorkspaceRemoved { workspace_id } if workspace_id == &child.workspace_id
    )));
    let child_row = database
        .collection::<Document>("agents")
        .find_one(doc! { "_id": child.id.as_str() })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(child_row.get_str("status").unwrap(), "deleted");
    assert!(!child_row.get_bool("work_pending").unwrap());
    assert!(child_row.get_str("work_lease_holder").is_err());
    if let Some(old_fence) = old_fence {
        assert!(child_row.get_i64("work_next_fence").unwrap() > old_fence as i64);
    }

    if let Some((command, operation_fence)) = startup {
        store
            .assert_b5_startup_interrupted(&child.id, &command, first_message.as_ref())
            .await;
        store
            .assert_b5_old_start_refused(&child.id, operation_fence)
            .await;
        if first_message.is_some() {
            assert_eq!(
                store.seal_retirement(&request).await.unwrap(),
                RetirementOutcome::Replayed(receipt),
            );
            store
                .assert_b5_startup_interrupted(&child.id, &command, first_message.as_ref())
                .await;
            database.drop().await.unwrap();
            return;
        }
    }

    let target = RetireTarget {
        sandbox_id: &parent.id,
        owner: &parent.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    let verify_pending = || async {
        assert_eq!(
            store
                .publish_retirement(&target, now_ms, Duration::from_secs(60))
                .await
                .unwrap(),
            RetirementPublication::Pending
        );
        assert!(!store.check_retirement_removal(&target, None).await.unwrap());
    };
    verify_pending().await;

    let outbox = store.outbox_debts();
    let candidates = outbox
        .due_in(&[sandbox_shard_id(parent.id.as_str())], now_ms, 32)
        .await
        .unwrap();
    let home = candidates
        .iter()
        .find(|debt| debt.kind == CompensationDebtKind::HomeStorageRelease)
        .unwrap();
    let debts = database.collection::<Document>("outbox_debts");
    let home_filter = doc! { "_id": &home.debt_key };
    let home_row = debts.find_one(home_filter.clone()).await.unwrap().unwrap();
    assert_eq!(home_row.get_str("status").unwrap(), "pending");
    assert_eq!(home.origin_fence, Some(receipt.op_fence));
    if matches!(boundary, Boundary::Starting) {
        assert_eq!(
            debts
                .delete_one(home_filter.clone())
                .await
                .unwrap()
                .deleted_count,
            1
        );
        verify_pending().await;
        debts.insert_one(home_row.clone()).await.unwrap();
        let ClaimOutcome::Claimed(claim) = outbox
            .claim_in(home, "test-outbox", now_ms, now_ms + 60_000)
            .await
            .unwrap()
        else {
            panic!("original home debt must be claimable");
        };
        assert_eq!(
            outbox
                .finish_claim(
                    &claim,
                    AttemptResult::DeadLetter {
                        error: AttemptError::ProofUnavailable,
                    },
                    now_ms,
                )
                .await
                .unwrap(),
            WriteDisposition::Applied(OutboxStatus::DeadLetter)
        );
        verify_pending().await;
        // Restore the fixture snapshot to exercise the successful attempt.
        debts
            .replace_one(home_filter.clone(), home_row)
            .await
            .unwrap();
    }
    let ClaimOutcome::Claimed(claim) = outbox
        .claim_in(home, "test-outbox", now_ms, now_ms + 60_000)
        .await
        .unwrap()
    else {
        panic!("exact home debt must be claimable");
    };
    let DebtPayload::Home(original) = &home.payload else {
        panic!("expected a release debt for the original confirmed Home");
    };
    assert_eq!(original.home, attachment.request);
    assert_eq!(original.receipt.as_ref(), Some(&attachment.receipt));
    let release = RecordingRetirementProvider::home_release_for(native.adapter.clone(), home);

    if matches!(boundary, Boundary::ReplacedUid) {
        native
            .api
            .state
            .lock()
            .unwrap()
            .rows
            .get_mut(api::MEMBER)
            .unwrap()["metadata"]["uid"] = json!("replacement");
    }
    if matches!(boundary, Boundary::UnknownDelete) {
        native.api.state.lock().unwrap().lose_member_delete = true;
    }
    let current = || true;
    let execute = || settle_claimed_home(&release, home, &claim, &current);
    let first = execute().await;
    if matches!(boundary, Boundary::ReplacedUid) {
        assert!(matches!(
            first,
            Err(HomeReleaseFailure::Permanent(
                AttemptError::AuthorityMismatch
            ))
        ));
        assert!(deletions(&native).is_empty());
        assert_eq!(
            native.api.state.lock().unwrap().rows[api::MEMBER]["metadata"]["uid"],
            "replacement"
        );
        verify_pending().await;
        database.drop().await.unwrap();
        return;
    }
    let settlement = if matches!(boundary, Boundary::UnknownDelete) {
        assert!(matches!(
            first,
            Err(HomeReleaseFailure::Retry(AttemptError::Unavailable))
        ));
        assert_eq!(
            deletions(&native),
            [native.claim_path.clone(), api::MEMBER.into()]
        );
        verify_pending().await;
        execute().await.unwrap()
    } else {
        first.unwrap()
    };
    assert!(matches!(settlement, AttemptResult::Settled { .. }));
    assert_eq!(
        outbox
            .finish_claim(&claim, settlement, now_ms)
            .await
            .unwrap(),
        WriteDisposition::Applied(OutboxStatus::Settled)
    );
    assert_eq!(
        native.transport.responses.load(Ordering::SeqCst),
        runtime_reads
    );
    assert_eq!(
        deletions(&native),
        [native.claim_path.clone(), api::MEMBER.into()]
    );
    {
        let api = native.api.state.lock().unwrap();
        assert!(!api.rows.contains_key(api::POD));
        assert!(!api.rows.contains_key(api::VOLUME));
    }
    if candidates
        .iter()
        .any(|debt| debt.kind == CompensationDebtKind::CredentialRevoke)
    {
        verify_pending().await;
    }
    if matches!(boundary, Boundary::Starting | Boundary::UnknownDelete) {
        for candidate in candidates
            .iter()
            .filter(|debt| debt.kind != CompensationDebtKind::HomeStorageRelease)
        {
            let ClaimOutcome::Claimed(claim) = outbox
                .claim_in(candidate, "test-outbox", now_ms, now_ms + 60_000)
                .await
                .unwrap()
            else {
                panic!("remaining external debt must be claimable");
            };
            assert_eq!(
                outbox
                    .finish_claim(
                        &claim,
                        AttemptResult::Settled {
                            evidence_id: "test-external-receipt".into(),
                        },
                        now_ms,
                    )
                    .await
                    .unwrap(),
                WriteDisposition::Applied(OutboxStatus::Settled)
            );
        }
        let home_row = debts.find_one(home_filter.clone()).await.unwrap().unwrap();
        debts
            .update_one(home_filter.clone(), doc! { "$unset": { "settlement": "" } })
            .await
            .unwrap();
        verify_pending().await;
        debts.replace_one(home_filter, home_row).await.unwrap();
        let RetirementPublication::Retired { purge_after } = store
            .publish_retirement(&target, now_ms, Duration::from_secs(60))
            .await
            .unwrap()
        else {
            panic!("all settled debts and exact home finality must permit retirement");
        };
        assert!(store.check_retirement_removal(&target, None).await.unwrap());
        assert_eq!(
            store.seal_retirement(&request).await.unwrap(),
            RetirementOutcome::Retired {
                receipt,
                purge_after
            }
        );
    }
    database.drop().await.unwrap();
}

async fn seed_children(
    store: &MongoSandboxStore,
    parent: &Sandbox,
    at: SystemTime,
    boundary: Boundary,
) -> (layer2_core::sandbox::Agent, Option<u64>) {
    let mut child = lifecycle_queue_tests::ready_agent(parent, at);
    child.conversation.runtime_generation = parent
        .runtime
        .as_ref()
        .and_then(|runtime| runtime.provision_generation);
    let workspace = lifecycle_recovery_tests::workspace_for(&child, at);
    store.create_workspace(workspace.clone()).await.unwrap();
    let count = if matches!(boundary, Boundary::NextPage) {
        65
    } else {
        1
    };
    let mut held = None;
    for index in 0..count {
        child.id.0 = format!("retirement-child-{index:04}");
        child.worktree_id.0 = format!("retirement-worktree-{index:04}");
        child.creation_key = child.id.to_string();
        child.status = AgentStatus::Failed;
        child.failure = Some(TypedFailure {
            class: "fixture_failure".into(),
            detail: "synthetic failure".into(),
        });
        if index == count - 1 && matches!(boundary, Boundary::Starting | Boundary::NextPage) {
            child.status = AgentStatus::Starting;
            child.failure = None;
            child.work.ready_at = rfc3339_at(at);
        }
        let name = format!("wt-{}", index + 1);
        store
            .create_worktree(layer2_core::sandbox::Worktree {
                id: child.worktree_id.clone(),
                workspace_id: workspace.id.clone(),
                sandbox_id: parent.id.clone(),
                owner: parent.owner.clone(),
                name: name.clone(),
                path: format!("{}/.worktrees/{name}", workspace.path),
                branch: format!("cma/{name}"),
                base_commit: "a".repeat(40),
                status: layer2_core::sandbox::WorktreeStatus::Ready,
                agent_id: Some(child.id.clone()),
                revision: 1,
            })
            .await
            .unwrap();
        store.create_agent(child.clone()).await.unwrap();
        if child.status == AgentStatus::Starting {
            held = Some(store.seed_b5_claimed_start(&child).await);
        }
    }
    (child, held)
}

fn deletions(fixture: &fixture::NativeFixture) -> Vec<String> {
    fixture
        .api
        .state
        .lock()
        .unwrap()
        .calls
        .iter()
        .filter_map(|(method, path)| (method == "DELETE").then_some(path.clone()))
        .collect()
}
