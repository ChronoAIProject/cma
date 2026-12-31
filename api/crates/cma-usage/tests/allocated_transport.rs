use cma_usage::allocated_transport_rules::*;

#[test]
fn checks_wire_receipt_and_cursor() {
    let stream = "00000000-0000-4000-0000-000000000000";
    assert!(allocated_wire_id(stream));
    assert!(!allocated_wire_id("00000000-0000-4000-0000-00000000000A"));
    assert!(!allocated_wire_id("00000000-0000-5000-0000-000000000000"));
    assert_eq!(
        allocated_wire_integer("9223372036854775807"),
        Ok(i64::MAX as u64)
    );
    for invalid in ["", "01", "+1", "9223372036854775808"] {
        assert_eq!(
            allocated_wire_integer(invalid),
            Err(TransportError::Invalid)
        );
    }
    assert_eq!(receipt_latest(0), 30_000);
    assert_eq!(receipt_latest(u128::MAX - 1), u128::MAX);

    let event = ReceiptEvent {
        event_id: "event",
        stream_id: stream,
        sequence: 7,
        digest: "digest",
        produced_at: 9,
    };
    let mut receipt = ReceiptFields {
        receipt_id: stream,
        event_id: "event",
        stream_id: stream,
        sequence: "7",
        digest: "digest",
        accepted_at: "30000",
    };
    assert_eq!(allocated_receipt_decision(&receipt, &event, 0), Ok(()));
    receipt.accepted_at = "30001";
    assert_eq!(
        allocated_receipt_decision(&receipt, &event, 0),
        Err(TransportError::Conflict)
    );
    receipt.accepted_at = "9";
    receipt.sequence = "bad";
    receipt.event_id = "other";
    assert_eq!(
        allocated_receipt_admission(&receipt, &event),
        Err(TransportError::Conflict)
    );
    assert_eq!(
        allocated_receipt_decision(&receipt, &event, 0),
        Err(TransportError::Conflict)
    );
    receipt.event_id = "event";
    assert_eq!(
        allocated_receipt_binding(&receipt, &event, 9, 30_000),
        Err(TransportError::Invalid)
    );
    assert_eq!(
        allocated_receipt_decision(&receipt, &event, 0),
        Err(TransportError::Invalid)
    );
    receipt.accepted_at = "bad";
    receipt.event_id = "other";
    assert_eq!(
        allocated_receipt_decision(&receipt, &event, 0),
        Err(TransportError::Invalid)
    );

    let digest = "a".repeat(64);
    assert!(allocated_cursor_head(0, None));
    assert!(!allocated_cursor_head(1, None));
    assert!(!allocated_cursor_head(0, Some(&digest)));
    assert!(allocated_cursor_head(1, Some(&digest)));
    let mut header = AllocatedCursorHeader {
        stream,
        contiguous: "2",
        validated: "2",
        highest: "3",
        head: Some(&digest),
        validated_head: Some(&digest),
        missing_count: 512,
    };
    let page = allocated_cursor_header(&header, stream).unwrap();
    assert_eq!((page.contiguous, page.validated, page.highest), (2, 2, 3));
    header.missing_count = 513;
    assert!(allocated_cursor_header(&header, stream).is_none());
    header.missing_count = 1;
    let other = "b".repeat(64);
    header.validated_head = Some(&other);
    assert!(allocated_cursor_header(&header, stream).is_none());
    header.validated = "1";
    assert!(allocated_cursor_header(&header, stream).is_some());

    let one = MissingRange {
        from: "3".into(),
        through: "3".into(),
    };
    let mut cursor = Cursor {
        stream_id: stream.into(),
        contiguous_sequence: "2".into(),
        validated_sequence: "2".into(),
        highest_sequence: "3".into(),
        head_digest: Some(digest.clone()),
        validated_head_digest: Some(digest),
        missing_ranges: vec![one.clone()],
    };
    assert!(allocated_cursor_ranges(2, 3, &cursor.missing_ranges));
    assert_eq!(cursor.validate(stream), Ok(2));
    cursor.missing_ranges.push(one);
    assert!(!allocated_cursor_ranges(2, 3, &cursor.missing_ranges));
    assert_eq!(cursor.validate(stream), Err(TransportError::Invalid));
}
