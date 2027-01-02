use crate::completeness_contract::digest_valid;
use crate::usage_outbox_rules::{decimal_prefix, outbox_decimal_rule, text_value};
use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::encode_utf8;

verus! {

pub open spec fn allocated_wire_uuid_byte(index: int, byte: u8) -> bool {
    if index == 8 || index == 13 || index == 18 || index == 23 {
        byte == b'-'
    } else if index == 14 {
        byte == b'4'
    } else {
        b'0' <= byte <= b'9' || b'a' <= byte <= b'f'
    }
}

pub open spec fn allocated_wire_id_rule(bytes: Seq<u8>, result: bool) -> bool {
    result == (bytes.len() == 36
        && forall |index: int| 0 <= index < 36 ==> allocated_wire_uuid_byte(index, #[trigger] bytes[index]))
}

pub open spec fn receipt_latest_rule(now: u128, result: u128) -> bool {
    &&& result as int <= now as int + 30_000
    &&& (result as int == now as int + 30_000 || result == u128::MAX)
}

pub open spec fn allocated_receipt_admission_rule(
    receipt: &ReceiptFields<'_>, event: &ReceiptEvent<'_>, result: Result<u64, TransportError>,
) -> bool {
    let accepted = receipt.accepted_at.spec_bytes();
    let identity = receipt.event_id@ == event.event_id@ && receipt.stream_id@ == event.stream_id@
        && allocated_wire_id_rule(receipt.receipt_id.spec_bytes(), true);
    match result {
        Ok(instant) => outbox_decimal_rule(accepted, Some(instant)) && identity,
        Err(TransportError::Invalid) => outbox_decimal_rule(accepted, None),
        Err(TransportError::Conflict) => !outbox_decimal_rule(accepted, None) && !identity,
        _ => false,
    }
}

pub open spec fn allocated_receipt_binding_rule(
    receipt: &ReceiptFields<'_>, event: &ReceiptEvent<'_>, accepted: u64,
    latest: u128, result: Result<(), TransportError>,
) -> bool {
    let sequence = receipt.sequence.spec_bytes();
    let invalid = outbox_decimal_rule(sequence, None);
    let bound = decimal_prefix(sequence) == event.sequence
        && receipt.digest@ == event.digest@ && event.produced_at <= accepted <= latest;
    match result {
        Ok(()) => !invalid && bound,
        Err(TransportError::Invalid) => invalid,
        Err(TransportError::Conflict) => !invalid && !bound,
        _ => false,
    }
}

pub open spec fn allocated_receipt_decision_rule(
    receipt: &ReceiptFields<'_>, event: &ReceiptEvent<'_>, now: u128,
    result: Result<(), TransportError>,
) -> bool {
    let accepted_text = receipt.accepted_at.spec_bytes();
    let sequence_text = receipt.sequence.spec_bytes();
    let accepted_valid = !outbox_decimal_rule(accepted_text, None);
    let sequence_valid = !outbox_decimal_rule(sequence_text, None);
    let identity = receipt.event_id@ == event.event_id@ && receipt.stream_id@ == event.stream_id@
        && allocated_wire_id_rule(receipt.receipt_id.spec_bytes(), true);
    let accepted = decimal_prefix(accepted_text);
    let bound = decimal_prefix(sequence_text) == event.sequence && receipt.digest@ == event.digest@
        && event.produced_at <= accepted <= now as int + 30_000;
    match result {
        Ok(()) => accepted_valid && identity && sequence_valid && bound,
        Err(TransportError::Invalid) => !accepted_valid || (identity && !sequence_valid),
        Err(TransportError::Conflict) => accepted_valid && (!identity || (sequence_valid && !bound)),
        _ => false,
    }
}

pub open spec fn allocated_cursor_head_rule(position: u64, head: Option<&str>, result: bool) -> bool {
    result == (head.is_none() == (position == 0)
        && (head matches Some(value) ==> digest_valid(value@)))
}

pub open spec fn cursor_header_values(
    observed_stream: Seq<char>, head: Option<Seq<char>>, validated_head: Option<Seq<char>>,
    missing_count: nat, stream: &str, contiguous: int, validated: int, highest: int,
) -> bool {
    &&& observed_stream == stream@
    &&& allocated_wire_id_rule(stream.spec_bytes(), true)
    &&& validated <= contiguous <= highest
    &&& head.is_none() == (contiguous == 0)
    &&& (head matches Some(value) ==> digest_valid(value))
    &&& validated_head.is_none() == (validated == 0)
    &&& (validated_head matches Some(value) ==> digest_valid(value))
    &&& (validated == contiguous ==> validated_head == head)
    &&& missing_count <= 512
}

pub open spec fn allocated_cursor_header_rule(
    cursor: &AllocatedCursorHeader<'_>, stream: &str, result: Option<AllocatedCursorBounds>,
) -> bool {
    let contiguous = cursor.contiguous.spec_bytes();
    let validated = cursor.validated.spec_bytes();
    let highest = cursor.highest.spec_bytes();
    match result {
        Some(bounds) => outbox_decimal_rule(contiguous, Some(bounds.contiguous))
            && outbox_decimal_rule(validated, Some(bounds.validated))
            && outbox_decimal_rule(highest, Some(bounds.highest))
            && cursor_header_values(
                cursor.stream@, text_value(cursor.head), text_value(cursor.validated_head), cursor.missing_count as nat,
                stream, bounds.contiguous as int, bounds.validated as int, bounds.highest as int,
            ),
        None => outbox_decimal_rule(contiguous, None)
            || outbox_decimal_rule(validated, None)
            || outbox_decimal_rule(highest, None)
            || !cursor_header_values(
                cursor.stream@, text_value(cursor.head), text_value(cursor.validated_head), cursor.missing_count as nat,
                stream, decimal_prefix(contiguous), decimal_prefix(validated), decimal_prefix(highest),
            ),
    }
}

pub open spec fn allocated_cursor_previous(
    contiguous: u64, ranges: Seq<MissingRange>, index: int,
) -> int {
    if index == 0 {
        contiguous as int
    } else {
        decimal_prefix(encode_utf8(ranges[index - 1].through@))
    }
}

pub open spec fn allocated_raw_range_at(
    contiguous: u64, highest: u64, ranges: Seq<MissingRange>, index: int,
) -> bool {
    let first = encode_utf8(ranges[index].from@);
    let last = encode_utf8(ranges[index].through@);
    &&& !outbox_decimal_rule(first, None)
    &&& !outbox_decimal_rule(last, None)
    &&& allocated_cursor_previous(contiguous, ranges, index) < decimal_prefix(first)
        <= decimal_prefix(last) <= highest
}

pub open spec fn allocated_cursor_ranges_rule(
    contiguous: u64, highest: u64, ranges: Seq<MissingRange>, result: bool,
) -> bool {
    result == forall |i: int| 0 <= i < ranges.len() ==> #[trigger] allocated_raw_range_at(contiguous, highest, ranges, i)
}

pub open spec fn allocated_cursor_rule(
    cursor: &Cursor, stream: &str, result: Result<u64, TransportError>,
) -> bool {
    let contiguous = encode_utf8(cursor.contiguous_sequence@);
    let validated = encode_utf8(cursor.validated_sequence@);
    let highest = encode_utf8(cursor.highest_sequence@);
    let head = match &cursor.head_digest { Some(value) => Some(value@), None => None };
    let validated_head = match &cursor.validated_head_digest { Some(value) => Some(value@), None => None };
    let admissible = !outbox_decimal_rule(contiguous, None)
        && !outbox_decimal_rule(validated, None)
        && !outbox_decimal_rule(highest, None)
        && cursor_header_values(
            cursor.stream_id@, head, validated_head, cursor.missing_ranges@.len(),
            stream, decimal_prefix(contiguous), decimal_prefix(validated), decimal_prefix(highest),
        )
        && allocated_cursor_ranges_rule(decimal_prefix(contiguous) as u64, decimal_prefix(highest) as u64, cursor.missing_ranges@, true);
    match result {
        Ok(value) => admissible && value as int == decimal_prefix(contiguous),
        Err(TransportError::Invalid) => !admissible,
        _ => false,
    }
}

pub open spec fn allocated_wire_integer_rule(value: Seq<u8>, result: Result<u64, TransportError>) -> bool {
    match result {
        Ok(number) => outbox_decimal_rule(value, Some(number)),
        Err(TransportError::Invalid) => outbox_decimal_rule(value, None),
        _ => false,
    }
}

}
