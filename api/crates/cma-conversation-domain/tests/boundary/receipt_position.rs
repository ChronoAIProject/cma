use cma_conversation_domain::receipt_position::{
    keeps_recorded_receipt, receipt_step, supports_reopened_output, valid_receipt_shape,
    ReceiptStep, RecordedReceipt,
};

const HELD: RecordedReceipt = RecordedReceipt {
    same_stream: true,
    cursor: 4,
    same_payload: true,
};

#[test]
fn a_receipt_names_a_position_and_a_digest() {
    let digest = "0123456789abcdefABCDEF".repeat(3)[..64].to_owned();
    assert!(valid_receipt_shape("native", 1, &digest));
    assert!(valid_receipt_shape(&"n".repeat(4096), u64::MAX, &digest));
    assert!(!valid_receipt_shape(&"n".repeat(4097), 1, &digest));
    assert!(!valid_receipt_shape("native", 0, &digest));
    assert!(!valid_receipt_shape("native", 1, &digest[1..]));
    for byte in 0..=127u8 {
        for index in [0, 31, 63] {
            let mut changed = digest.clone().into_bytes();
            changed[index] = byte;
            let changed = String::from_utf8(changed).unwrap();
            assert_eq!(
                valid_receipt_shape("native", 1, &changed),
                byte.is_ascii_hexdigit()
            );
        }
    }
    assert!(!valid_receipt_shape("native", 1, &"é".repeat(32)));
}

#[test]
fn receipts_of_one_stream_advance_by_one() {
    assert_eq!(receipt_step(None, 1), ReceiptStep::Next);
    assert_eq!(receipt_step(None, 0), ReceiptStep::Discontinuous);
    assert_eq!(receipt_step(None, 2), ReceiptStep::Discontinuous);
    for (cursor, same_payload, expected) in [
        (3, false, ReceiptStep::Replayed),
        (4, true, ReceiptStep::Replayed),
        (4, false, ReceiptStep::Discontinuous),
        (5, false, ReceiptStep::Next),
        (6, true, ReceiptStep::Discontinuous),
    ] {
        let recorded = RecordedReceipt {
            same_payload,
            ..HELD
        };
        assert_eq!(receipt_step(Some(recorded), cursor), expected);
        let foreign = RecordedReceipt {
            same_stream: false,
            ..recorded
        };
        assert_eq!(
            receipt_step(Some(foreign), cursor),
            ReceiptStep::Discontinuous
        );
    }
    let last = RecordedReceipt {
        cursor: u64::MAX,
        ..HELD
    };
    assert_eq!(receipt_step(Some(last), u64::MAX), ReceiptStep::Replayed);
}

#[test]
fn a_reopened_conversation_needs_a_supporting_checkpoint() {
    assert!(supports_reopened_output(2, Some(3), 7, 7, false));
    assert!(supports_reopened_output(3, Some(3), 9, 7, true));
    assert!(!supports_reopened_output(2, Some(3), 8, 7, false));
    assert!(!supports_reopened_output(3, Some(3), 7, 7, false));
    assert!(!supports_reopened_output(4, Some(3), 7, 7, false));
    assert!(!supports_reopened_output(2, None, 7, 7, true));
}

#[test]
fn a_late_terminal_keeps_the_later_receipt() {
    for late_terminal in [false, true] {
        assert!(keeps_recorded_receipt(None, Some(4), late_terminal));
        assert_eq!(
            keeps_recorded_receipt(Some(3), Some(4), late_terminal),
            late_terminal
        );
        assert!(!keeps_recorded_receipt(Some(4), Some(4), late_terminal));
        assert!(!keeps_recorded_receipt(Some(1), None, late_terminal));
        assert!(!keeps_recorded_receipt(None, None, late_terminal));
    }
}
