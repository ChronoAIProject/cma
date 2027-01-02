use cma_usage::completeness_delivery_rules::*;

#[test]
fn keeps_completeness_delivery_boundaries() {
    let uuid = "00000000-0000-4000-0000-000000000001";
    let receipt = CompletenessReceiptFields {
        statement: "statement",
        receipt: uuid,
        digest: "digest",
        accepted_at: "1",
        custody: "persisted",
    };
    assert!(completeness_receipt_custody(
        &receipt,
        "statement",
        "digest"
    ));
    assert!(!completeness_receipt_custody(
        &receipt,
        "different",
        "digest"
    ));
    assert!(!completeness_receipt_custody(
        &receipt,
        "statement",
        "different"
    ));
    for invalid in ["0", "01", "-1", "9223372036854775808"] {
        let fields = CompletenessReceiptFields {
            accepted_at: invalid,
            ..receipt
        };
        assert!(!completeness_receipt_custody(
            &fields,
            "statement",
            "digest"
        ));
    }

    let page = completeness_delivery_page(true, "namespace", "previous").unwrap();
    assert_eq!(
        (
            page.namespace,
            page.after,
            page.separator,
            page.upper_suffix,
            page.limit
        ),
        ("namespace", "previous", "/", "0", 32)
    );
    assert!(completeness_delivery_page(false, "namespace", "previous").is_none());
    let stored = format!("namespace/{uuid}");
    assert!(completeness_scoped_id(&stored, "namespace/", uuid));
    assert!(!completeness_scoped_id(&stored, "different/", uuid));
    assert!(!completeness_scoped_id(
        "namespace/not-an-id",
        "namespace/",
        "not-an-id"
    ));

    assert_eq!(
        completeness_deadline(500, COMPLETENESS_LEASE_MS),
        Some(120_500)
    );
    assert_eq!(completeness_deadline(i64::MAX - 1, 1), Some(i64::MAX));
    assert_eq!(completeness_deadline(i64::MAX, 1), None);
    assert!(matches!(
        completeness_delivery_finish(CompletenessDeliveryOutcome::Accepted(7)),
        CompletenessFinish::Accept(7)
    ));
    for (seconds, expected) in [(0, 1000), (31, 31_000), (u64::MAX, 3_600_000)] {
        assert!(
            matches!(completeness_delivery_finish::<u64>(CompletenessDeliveryOutcome::Retry(seconds)), CompletenessFinish::DueAfter { delay, release: false } if delay == expected)
        );
    }
    assert!(matches!(
        completeness_delivery_finish::<u64>(CompletenessDeliveryOutcome::Hold),
        CompletenessFinish::Hold
    ));
    assert!(matches!(
        completeness_delivery_finish::<u64>(CompletenessDeliveryOutcome::WaitForPredecessor(12)),
        CompletenessFinish::DueAfter {
            delay: 12_000,
            release: true
        }
    ));
    assert!(matches!(
        completeness_delivery_finish::<u64>(CompletenessDeliveryOutcome::HoldStream),
        CompletenessFinish::HoldStream
    ));
    assert_eq!(completeness_next_generation(Some(4)), Some(5));
    assert_eq!(completeness_next_generation(Some(i64::MAX)), None);
    assert_eq!(completeness_next_generation(None), None);
    assert_eq!(completeness_stream_restriction(None), Some(false));
    assert_eq!(completeness_stream_restriction(Some(None)), None);
    assert_eq!(
        completeness_stream_restriction(Some(Some(true))),
        Some(true)
    );
}
