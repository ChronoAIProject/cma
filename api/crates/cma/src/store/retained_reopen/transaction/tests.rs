use super::*;

#[test]
fn idle_reopen_receipt_keeps_the_original_fence_after_takeover() {
    use crate::store::sandbox_maintenance::mongo_integration_tests::active_sandbox;
    use layer2_core::sandbox::{RetainedReopenProof, TypedFailure};

    let mut parent = active_sandbox("sbx_idle_reopen_fixture");
    parent.revision = 2;
    let key = "a".repeat(64);
    let lease = ActiveOpLease::successor(
        None,
        operation_id(&parent, 1, &key, 1),
        MajorOpKind::ReviveSandbox,
        "fixture-member".into(),
        1_000,
    )
    .unwrap();
    let takeover = lease.take_over("fixture-successor".into(), 7_000).unwrap();
    let mut receipt = RetainedReopenReceipt {
        version: 1,
        owner: parent.owner.clone(),
        sandbox_id: parent.id.clone(),
        expected_revision: 1,
        key_sha256: key,
        snapshot_sha256: "b".repeat(64),
        result_sha256: "c".repeat(64),
        original_failure: TypedFailure {
            class: "runtime_lost".into(),
            detail: "fixture".into(),
        },
        proof: RetainedReopenProof {
            expected_runtime: parent.runtime.clone().unwrap(),
            observed_boot: "d".repeat(32),
            home_identity: "e".repeat(64),
            provider_plan: serde_json::Value::Null,
            provider_plan_sha256: "f".repeat(64),
            histories: Vec::new(),
        },
        accepted: RetainedReopenAccepted {
            operation_id: lease.op_id,
            revision: 2,
            accepted_at: "2026-09-05T00:30:00Z".into(),
        },
    };
    assert!(validate_receipt(&receipt, &parent).is_err());
    parent.hydrate_operation_lease(Some(takeover.clone()));
    validate_receipt(&receipt, &parent).unwrap();
    let admitted = receipt.accepted.operation_id.clone();
    parent.lifecycle.next_authority = 8;
    let canonical_legacy = format!("sandbox-lifecycle-v1:{}:7", parent.id);
    for damaged in [
        String::new(),
        "sandbox-lifecycle-v1:another-sandbox:7".into(),
        admitted.strip_prefix(OPERATION_PREFIX).unwrap().into(),
        canonical_legacy.clone(),
    ] {
        receipt.accepted.operation_id = damaged;
        assert!(validate_receipt(&receipt, &parent).is_err());
    }
    receipt.accepted.operation_id =
        operation_id(&parent, 1, &receipt.key_sha256, takeover.op_fence);
    assert!(validate_receipt(&receipt, &parent).is_err());

    // A later lease can leave an earlier numbered receipt in event history.
    let next = ActiveOpLease::successor(
        Some(&takeover),
        "fixture-later-operation".into(),
        MajorOpKind::PauseSandbox,
        "fixture-successor".into(),
        20_000,
    )
    .unwrap();
    parent.revision = 4;
    parent.hydrate_operation_lease(Some(next));
    receipt.accepted.operation_id = admitted.clone();
    validate_receipt(&receipt, &parent).unwrap();
    receipt.accepted.operation_id = admitted.strip_prefix(OPERATION_PREFIX).unwrap().into();
    assert!(validate_receipt(&receipt, &parent).is_err());

    parent.hydrate_operation_lease(None);
    receipt.accepted.operation_id = canonical_legacy;
    validate_receipt(&receipt, &parent).unwrap();
    parent.lifecycle.next_authority = 7;
    assert!(validate_receipt(&receipt, &parent).is_err());
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn idle_reopen_samples_server_time_in_the_admission_session_only() {
    use crate::store::retained_reopen::mongo_fixtures::reopen_fixture;
    use mongodb::{
        event::{command::CommandEvent, EventHandler},
        options::ClientOptions,
        Client,
    };
    use std::sync::{Arc, Mutex};

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable MongoDB required");
    let commands = Arc::new(Mutex::new(Vec::new()));
    let trace = commands.clone();
    let mut options = ClientOptions::parse(uri).await.unwrap();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            trace
                .lock()
                .unwrap()
                .push((event.command_name, event.command));
        }
    }));
    let client = Client::with_options(options).unwrap();
    let name = format!("s1_reopen_clock_{}", uuid::Uuid::new_v4().simple());
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let request = reopen_fixture(&store, "sbx_s1_reopen_clock").await;
    commands.lock().unwrap().clear();

    let accepted = super::super::admit(&store, request.clone()).await.unwrap();
    let fresh = std::mem::take(&mut *commands.lock().unwrap());
    assert_eq!(
        super::super::admit(&store, request).await.unwrap(),
        accepted
    );
    let replay = std::mem::take(&mut *commands.lock().unwrap());
    client.database(&name).drop().await.unwrap();

    let clock = fresh
        .iter()
        .filter(|(name, cmd)| name == "aggregate" && cmd.to_string().contains("now_ms"))
        .collect::<Vec<_>>();
    let [(_, clock)] = clock.as_slice() else {
        panic!("fresh admission must use one clock projection");
    };
    assert!(!clock.get_bool("autocommit").unwrap());
    let commit = fresh
        .iter()
        .find(|(name, _)| name == "commitTransaction")
        .map(|(_, cmd)| cmd)
        .expect("fresh admission must commit");
    assert_eq!(clock.get("lsid"), commit.get("lsid"));
    assert_eq!(clock.get("txnNumber"), commit.get("txnNumber"));
    assert!(clock.contains_key("txnNumber"));
    assert!(!fresh.iter().chain(&replay).any(|(name, _)| name == "hello"));
    assert!(!replay.iter().any(|(name, cmd)| name == "commitTransaction"
        || (name == "aggregate" && cmd.to_string().contains("now_ms"))));
}
