use cma_usage::{allocated_delivery_rules::*, allocated_transport_rules::ReceiptFields};

#[test]
fn delivery_preserves_claim_fences() {
    assert!(matches!(
        delivery_claim_read(Some(17)),
        DeliveryClaimRead::Pending(17)
    ));
    assert!(matches!(
        delivery_claim_read::<u64>(None),
        DeliveryClaimRead::Latest
    ));
    assert_eq!(delivery_predecessor(1), None);
    assert_eq!(delivery_predecessor(2), Some(1));
    assert!(delivery_predecessor_accepted(Some(
        DeliveryStatus::Accepted
    )));
    assert!(!delivery_predecessor_accepted(Some(
        DeliveryStatus::Pending
    )));
    assert!(!delivery_predecessor_accepted(None));

    let destination = "a".repeat(64);
    let previous = PreviousDelivery {
        destination: &destination,
        status: DeliveryStatus::Pending,
        generation: 7,
    };
    assert!(matches!(
        delivery_claim_generation(None, &destination, false),
        DeliveryClaimGeneration::Claim(1)
    ));
    assert!(matches!(
        delivery_claim_generation(Some(&previous), &destination, false),
        DeliveryClaimGeneration::Claim(8)
    ));
    assert!(matches!(
        delivery_claim_generation(Some(&previous), "other", false),
        DeliveryClaimGeneration::Skip
    ));
    assert!(matches!(
        delivery_claim_generation(Some(&previous), &destination, true),
        DeliveryClaimGeneration::Skip
    ));
    let overflow = PreviousDelivery {
        status: DeliveryStatus::Accepted,
        generation: i64::MAX,
        ..previous
    };
    assert!(matches!(
        delivery_claim_generation(Some(&overflow), &destination, true),
        DeliveryClaimGeneration::Corrupt
    ));

    assert!(delivery_claim_readback(8, "attempt", 8, "attempt"));
    assert!(!delivery_claim_readback(7, "attempt", 8, "attempt"));
    assert!(!delivery_claim_readback(8, "other", 8, "attempt"));
    assert_eq!(
        delivery_claim_key("stream", "event", 8),
        Some(("stream", "event", 8))
    );
    assert_eq!(delivery_claim_key("stream", "event", -1), None);
    assert!(!delivery_claim_is_audit(false, false));
    assert!(delivery_claim_is_audit(false, true));
    assert!(delivery_claim_is_audit(true, false));

    let pending = DeliveryStateHeader {
        version: 1,
        destination: &destination,
        generation: 1,
        status: DeliveryStatus::Pending,
        attempt_version: Some(4),
        receipt_present: false,
    };
    assert!(delivery_state_header(&pending));
    let mut accepted = DeliveryStateHeader {
        status: DeliveryStatus::Accepted,
        ..pending
    };
    assert!(!delivery_state_header(&accepted));
    accepted.receipt_present = true;
    assert!(delivery_state_header(&accepted));
    accepted.attempt_version = Some(5);
    assert!(!delivery_state_header(&accepted));

    let receipt = ReceiptFields {
        receipt_id: "receipt",
        event_id: "event",
        stream_id: "stream",
        sequence: "8",
        digest: "original",
        accepted_at: "9",
    };
    let changed = ReceiptFields {
        digest: "altered",
        ..receipt
    };
    assert!(!delivery_retained_receipt(Some(&receipt), changed));
    assert!(delivery_retained_receipt(None, ReceiptFields { ..receipt }));
    assert!(delivery_retained_receipt(
        Some(&receipt),
        ReceiptFields { ..receipt }
    ));

    let accepted = delivery_finish(DeliveryFinish::Accepted(42));
    assert!(matches!(
        accepted.effect,
        DeliveryFinishEffect::WriteAttempt
    ));
    assert_eq!(accepted.status, DeliveryStatus::Accepted);
    assert_eq!(accepted.receipt, Some(42));
    assert_eq!(accepted.delay, 600);
    let short = delivery_finish::<u64>(DeliveryFinish::Retry {
        seconds: 0,
        reason: "retry",
    });
    let long = delivery_finish::<u64>(DeliveryFinish::Retry {
        seconds: u64::MAX,
        reason: "retry",
    });
    assert_eq!(short.delay, 1);
    assert_eq!(long.delay, 3600);
    let hold = delivery_finish::<u64>(DeliveryFinish::Hold("hold"));
    assert!(matches!(hold.effect, DeliveryFinishEffect::WriteAttempt));
    assert_eq!(hold.reason, Some("hold"));
    let forbidden = delivery_finish::<u64>(DeliveryFinish::ProducerForbidden);
    assert!(matches!(
        forbidden.effect,
        DeliveryFinishEffect::FenceProducer
    ));
    assert_eq!(forbidden.reason, Some("producer_forbidden"));
    assert_eq!(forbidden.delay, 0);

    let allocated = vec!["b".into(), "a".into()];
    let measured = vec!["e".into(), "b".into(), "d".into()];
    assert_eq!(
        delivery_sorted_streams(&allocated, &measured),
        ["a", "b", "d", "e"]
    );
    let many = (0..40).rev().map(|i| format!("{i:02}")).collect::<Vec<_>>();
    let merged = delivery_sorted_streams(&[], &many);
    assert_eq!(merged.len(), 32);
    assert_eq!(merged[0], "00");
    assert_eq!(merged[31], "31");
}

#[cfg(feature = "reporting")]
#[test]
fn stored_delivery_preserves_the_previous_bson_shape() {
    use cma_usage::allocated_delivery::StoredDeliveryState;
    use mongodb::bson::{doc, Bson, DateTime};

    let cursor = doc! {
        "stream_id": "stream",
        "contiguous_sequence": "1",
        "validated_sequence": "1",
        "highest_sequence": "3",
        "head_digest": Bson::Null,
        "missing_ranges": [{"from": "2", "through": "2"}],
        "snapshot": "previous-observation",
        "next_cursor": "previous-page",
    };
    for status in ["pending", "accepted", "held", "producer_forbidden"] {
        let previous = Bson::Document(doc! {
            "version": 1_i32,
            "destination": "a".repeat(64),
            "attempt_id": "00000000-0000-4000-8000-000000000001",
            "generation": 7_i64,
            "lease_until": DateTime::from_millis(10),
            "due_at": DateTime::from_millis(20),
            "status": status,
            "reason": Bson::Null,
            "receipt": Bson::Null,
            "cursor": &cursor,
        });
        let current: StoredDeliveryState =
            mongodb::bson::deserialize_from_bson(previous.clone()).unwrap();
        assert_eq!(
            mongodb::bson::serialize_to_bson(&current).unwrap(),
            previous
        );
    }
}
