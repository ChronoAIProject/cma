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

    assert!(completeness_claim_identity(
        "statement",
        "statement",
        "namespace",
        "namespace",
        "digest",
        "digest"
    ));
    assert!(!completeness_claim_identity(
        "statement",
        "statement",
        "different",
        "namespace",
        "digest",
        "digest"
    ));
    assert!(!completeness_claim_identity(
        "statement",
        "statement",
        "namespace",
        "namespace",
        "changed",
        "digest"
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
            matches!(completeness_delivery_finish::<u64>(CompletenessDeliveryOutcome::Retry(seconds)), CompletenessFinish::DueAfter(delay) if delay == expected)
        );
    }
    assert!(matches!(
        completeness_delivery_finish::<u64>(CompletenessDeliveryOutcome::Hold),
        CompletenessFinish::Hold
    ));
}
