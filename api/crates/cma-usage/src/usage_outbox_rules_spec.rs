use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn text_value(text: Option<&str>) -> Option<Seq<char>> {
    match text {
        Some(value) => Some(value@),
        None => None,
    }
}

pub open spec fn same_text(left: Option<&str>, right: Option<&str>) -> bool {
    text_value(left) == text_value(right)
}

pub open spec fn same_outbox_text_rule(left: Option<&str>, right: Option<&str>, result: bool) -> bool {
    result <==> same_text(left, right)
}

pub open spec fn outbox_envelope_rule(
    size: usize, version: Option<i64>, disposition: Option<&str>, result: bool,
) -> bool {
    result <==> 1 <= size <= 524_288 && version == Some(1)
        && text_value(disposition) == Some("nonbillable_shadow"@)
}

pub open spec fn outbox_identity_rule(
    payload: &OutboxIdentity<'_>, stored: &StoredOutboxIdentity<'_>, digest: &str, result: bool,
) -> bool {
    let stored_sequence = if payload.sequence <= i64::MAX { Some(payload.sequence as i64) } else { None };
    result <==> {
        &&& payload.schema_version == Some(1)
        &&& payload.sequence > 0
        &&& payload.namespace.is_some()
        &&& text_value(stored.event_id) == Some(payload.event_id@)
        &&& text_value(stored.stream_id) == Some(payload.stream_id@)
        &&& stored.sequence == stored_sequence
        &&& text_value(stored.digest) == Some(digest@)
        &&& text_value(stored.owner) == text_value(payload.owner)
        &&& text_value(stored.sandbox_id) == text_value(payload.sandbox_id)
    }
}

pub open spec fn outbox_bytes_rule(payload: &[u8], canonical: &[u8], result: bool) -> bool {
    result <==> payload@ == canonical@
}

pub open spec fn decimal_prefix(bytes: Seq<u8>) -> int
    decreases bytes.len()
{
    if bytes.len() == 0 {
        0
    } else {
        10 * decimal_prefix(bytes.drop_last()) + bytes.last() as int - b'0' as int
    }
}

pub open spec fn decimal_digits(bytes: Seq<u8>, end: int) -> bool {
    forall |offset: int| 0 <= offset < end ==> b'0' <= #[trigger] bytes[offset] <= b'9'
}

pub open spec fn decimal_prefixes_fit(bytes: Seq<u8>, end: int) -> bool {
    forall |offset: int| 0 <= offset <= end ==> #[trigger] decimal_prefix(bytes.take(offset)) <= i64::MAX
}

pub open spec fn outbox_decimal_rule(bytes: Seq<u8>, result: Option<u64>) -> bool {
    let canonical = 1 <= bytes.len() <= 19
        && (bytes.len() > 1 ==> bytes[0] != b'0')
        && decimal_digits(bytes, bytes.len() as int)
        && decimal_prefixes_fit(bytes, bytes.len() as int);
    match result {
        Some(value) => canonical && value as int == decimal_prefix(bytes),
        None => !canonical,
    }
}

proof fn decimal_prefix_step(bytes: Seq<u8>, offset: int)
    requires 0 <= offset < bytes.len(),
    ensures decimal_prefix(bytes.take(offset + 1)) ==
        10 * decimal_prefix(bytes.take(offset)) + bytes[offset] as int - b'0' as int,
{
    let next = bytes.take(offset + 1);
    assert(next.drop_last() =~= bytes.take(offset));
    assert(next.last() == bytes[offset]);
    reveal_with_fuel(decimal_prefix, 2);
}

}
