use cma_operation_runner::agent_ownership::{
    failure_record::{failure_update, record_failure},
    member_admission::{store_deadline, MemberAdmission},
    OwnershipError, OwnershipToken,
};
use cma_sandbox_contract::owner_protocol::{
    OwnershipFailure, OwnershipFailureReason, OwnershipPhase,
};
use cma_types::AgentId;
use mongodb::{
    bson::{doc, Document},
    Client, Collection,
};
use sha2::{Digest, Sha256};

fn token() -> OwnershipToken {
    OwnershipToken {
        agent_id: AgentId("failure-agent".into()),
        instance_id: "failure-member".into(),
        epoch: 9,
        protocol: 1,
    }
}

fn failure() -> OwnershipFailure {
    OwnershipFailure {
        phase: OwnershipPhase::Challenge,
        reason: OwnershipFailureReason::LeaseMismatch,
        http_status: Some(200),
        protocol: Some(2),
        lease_ms: Some(u64::MAX),
    }
}

#[test]
fn the_first_failure_of_an_owner_is_kept_by_the_update_itself() {
    let update = failure_update(&token(), failure()).unwrap();
    assert_eq!(update.len(), 1);
    let condition = update[0]
        .get_document("$set")
        .unwrap()
        .get_document("receiver_failure")
        .unwrap()
        .get_array("$cond")
        .unwrap();
    let member = format!("{:x}", Sha256::digest("failure-member"));
    assert_eq!(
        condition[0].as_document().unwrap(),
        &doc! {"$and": [
            {"$eq": ["$receiver_failure.owner_epoch", 9_i64]},
            {"$eq": ["$receiver_failure.owner_instance_sha256", {"$literal": &member}]},
            {"$eq": ["$receiver_failure.owner_protocol", 1_i64]},
        ]}
    );
    assert_eq!(condition[1].as_str(), Some("$receiver_failure"));
    let replacement = condition[2]
        .as_document()
        .unwrap()
        .get_array("$mergeObjects")
        .unwrap();
    let record = replacement[0]
        .as_document()
        .unwrap()
        .get_document("$literal")
        .unwrap();
    assert_eq!(record.get_str("reason").unwrap(), "lease_mismatch");
    assert_eq!(record.get_i32("http_status").unwrap(), 200);
    // The whole advertised u64 range survives, which a BSON integer cannot hold.
    assert_eq!(
        record.get_decimal128("lease_ms").unwrap().to_string(),
        u64::MAX.to_string()
    );
    assert_eq!(
        replacement[1].as_document().unwrap(),
        &doc! {"observed_at": "$$NOW"}
    );
    assert!(!format!("{update:?}").contains("failure-member"));
}

/// Nothing listens on this address, so a write that is attempted cannot succeed.
async fn unreachable_owners() -> Collection<Document> {
    Client::with_uri_str("mongodb://127.0.0.1:1/?serverSelectionTimeoutMS=50")
        .await
        .unwrap()
        .database("unused")
        .collection("owners")
}

#[tokio::test]
async fn a_failure_record_is_refused_while_disabled_or_behind_another_writer() {
    let owners = unreachable_owners().await;
    let token = token();
    assert_eq!(
        record_failure(&owners, None, false, &token, failure()).await,
        Err(OwnershipError::Unavailable(
            "receiver diagnostics are disabled".into()
        ))
    );

    let admission = MemberAdmission::new(token.instance_id.clone());
    let renewal = admission
        .admit_member(&token.instance_id, store_deadline(), "renew_batch")
        .await
        .unwrap();
    assert_eq!(
        record_failure(&owners, Some(&admission), true, &token, failure()).await,
        Err(OwnershipError::Unavailable(
            "owner busy during diagnostic write".into()
        ))
    );
    assert_eq!(renewal.waiting_writers(), 0);
    drop(renewal);
    // With the member free the write itself is attempted.
    let attempted = record_failure(&owners, Some(&admission), true, &token, failure()).await;
    assert!(matches!(
        attempted,
        Err(OwnershipError::Unavailable(reason)) if reason != "owner busy during diagnostic write"
    ));
}
