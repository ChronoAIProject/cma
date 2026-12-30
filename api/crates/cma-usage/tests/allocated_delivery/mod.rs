use cma_usage::usage_export::{
    delivery_state::{
        claim_predecessor, plan_claim, plan_completion, state, DeliveryAttempt, DeliveryOutcome,
        Status,
    },
    Custody, EvidenceError, FrozenUsageEvent, Receipt,
};
use mongodb::bson::{self, doc, Bson, DateTime, Document};

const EVENT: &str = "00000000-0000-4000-8000-000000000003";
const STREAM: &str = "00000000-0000-4000-8000-000000000001";
const CLAIM: &str = "00000000-0000-4000-8000-000000000004";
const DIGEST: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

fn event() -> FrozenUsageEvent {
    FrozenUsageEvent {
        event_id: EVENT.into(),
        stream_id: STREAM.into(),
        namespace: "example".into(),
        sequence: 2,
        digest: DIGEST.into(),
        produced_at_ms: 60_000,
        payload: vec![],
    }
}

fn prior_state(cursor: Bson) -> Document {
    doc! {
        "version": 1_i32, "destination": "a".repeat(64), "attempt_id": CLAIM,
        "generation": 4_i64, "lease_until": DateTime::from_millis(0),
        "due_at": DateTime::from_millis(0), "status": "pending",
        "reason": Bson::Null, "receipt": Bson::Null, "cursor": cursor,
    }
}

#[test]
fn allocated_delivery_preserves_v1_cursor_and_claim_coordinates() {
    let cursor = doc! {
        "stream_id": STREAM, "contiguous_sequence": "1", "validated_sequence": "1",
        "highest_sequence": "3", "head_digest": DIGEST,
        "missing_ranges": [{"from": "2", "through": "2"}],
        "snapshot": "previous-observation", "next_cursor": "next-page",
    };
    let old = prior_state(Bson::Document(cursor.clone()));
    let retained = state(&doc! {"delivery": &old}).unwrap().unwrap();
    assert_eq!(bson::serialize_to_document(&retained).unwrap(), old);
    assert_eq!(claim_predecessor(1), None);
    assert_eq!(claim_predecessor(2), Some(1));
    assert!(
        plan_claim(&event(), &"b".repeat(64), false, Some(retained.clone()))
            .unwrap()
            .is_none()
    );
    assert!(
        plan_claim(&event(), &"a".repeat(64), true, Some(retained.clone()))
            .unwrap()
            .is_none()
    );
    let next = plan_claim(&event(), &"a".repeat(64), false, Some(retained))
        .unwrap()
        .unwrap();
    assert_eq!(next.generation, 5);
    let saved = bson::serialize_to_document(&next).unwrap();
    assert_eq!(saved.get_document("cursor").unwrap(), &cursor);
    assert_eq!(
        saved.get_str("attempt_id").unwrap(),
        "2875959f-b9f4-41ff-83a1-a93f79d913a0"
    );
    let mut malformed = old;
    malformed.insert("status", "accepted");
    assert!(matches!(
        state(&doc! {"delivery":malformed}),
        Err(EvidenceError::Corrupt)
    ));
    let mut unversioned = cursor;
    unversioned.insert("validated_head_digest", DIGEST);
    let changed = prior_state(Bson::Document(unversioned));
    assert!(matches!(
        state(&doc! {"delivery":changed}),
        Err(EvidenceError::Corrupt)
    ));
}

#[test]
fn allocated_delivery_completion_binds_receipt_and_exact_delays() {
    let mut attempt = DeliveryAttempt {
        event: event(),
        destination: "a".repeat(64),
        attempt_id: CLAIM.into(),
        generation: 4,
        audit: false,
        retained_receipt: None,
    };
    let retry = plan_completion(
        &attempt,
        DeliveryOutcome::Retry {
            seconds: u64::MAX,
            reason: "busy",
        },
    )
    .unwrap();
    assert_eq!(retry.status, Status::Pending);
    assert_eq!(
        retry.update,
        vec![doc! {"$set":{
            "delivery.status":{"$literal":"pending"},
            "delivery.reason":{"$literal":"busy"},
            "delivery.receipt":"$delivery.receipt",
            "delivery.lease_until":"$$NOW",
            "delivery.due_at":{"$dateAdd":{"startDate":"$$NOW","unit":"second","amount":3600_i64}},
        }}]
    );
    let forbidden = plan_completion(&attempt, DeliveryOutcome::ProducerForbidden).unwrap();
    assert_eq!(forbidden.status, Status::ProducerForbidden);
    let update = forbidden.update[0].get_document("$set").unwrap();
    assert_eq!(
        update.get_document("delivery.reason").unwrap(),
        &doc! {"$literal":"producer_forbidden"}
    );
    let accepted = Receipt {
        receipt_id: "00000000-0000-4000-8000-000000000005".into(),
        event_id: EVENT.into(),
        stream_id: STREAM.into(),
        sequence: "2".into(),
        payload_digest: DIGEST.into(),
        accepted_at_ms: "60000".into(),
        custody: Custody::Persisted,
    };
    let plan = plan_completion(&attempt, DeliveryOutcome::Accepted(accepted.clone())).unwrap();
    assert_eq!(plan.status, Status::Accepted);
    let update = plan.update[0].get_document("$set").unwrap();
    assert_eq!(
        update.get_document("delivery.due_at").unwrap(),
        &doc! {
            "$dateAdd":{"startDate":"$$NOW","unit":"second","amount":600_i64}
        }
    );
    attempt.retained_receipt = Some(accepted.clone());
    let mut different = accepted;
    different.receipt_id = "00000000-0000-4000-8000-000000000006".into();
    assert!(matches!(
        plan_completion(&attempt, DeliveryOutcome::Accepted(different)),
        Err(EvidenceError::Corrupt)
    ));
}
