#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("usage_outbox_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct OutboxIdentity<'a> {
    pub schema_version: Option<i64>,
    pub event_id: &'a str,
    pub stream_id: &'a str,
    pub namespace: Option<&'a str>,
    pub sequence: u64,
    pub owner: Option<&'a str>,
    pub sandbox_id: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StoredOutboxIdentity<'a> {
    pub event_id: Option<&'a str>,
    pub stream_id: Option<&'a str>,
    pub sequence: Option<i64>,
    pub digest: Option<&'a str>,
    pub owner: Option<&'a str>,
    pub sandbox_id: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    outbox_envelope_rule(size, version, disposition, result),
))]
pub fn outbox_envelope(size: usize, version: Option<i64>, disposition: Option<&str>) -> bool {
    size > 0
        && size <= 512 * 1024
        && version == Some(1)
        && same_outbox_text(disposition, Some("nonbillable_shadow"))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    same_outbox_text_rule(left, right, result),
))]
pub fn same_outbox_text(left: Option<&str>, right: Option<&str>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => left == right,
        (None, None) => true,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    outbox_identity_rule(payload, stored, digest, result),
))]
pub fn outbox_identity(
    payload: &OutboxIdentity<'_>,
    stored: &StoredOutboxIdentity<'_>,
    digest: &str,
) -> bool {
    let sequence = if payload.sequence <= i64::MAX as u64 {
        Some(payload.sequence as i64)
    } else {
        None
    };
    payload.schema_version == Some(1)
        && payload.sequence != 0
        && payload.namespace.is_some()
        && same_outbox_text(stored.event_id, Some(payload.event_id))
        && same_outbox_text(stored.stream_id, Some(payload.stream_id))
        && stored.sequence == sequence
        && same_outbox_text(stored.digest, Some(digest))
        && same_outbox_text(stored.owner, payload.owner)
        && same_outbox_text(stored.sandbox_id, payload.sandbox_id)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    outbox_bytes_rule(payload, canonical, result),
))]
pub fn outbox_bytes_match(payload: &[u8], canonical: &[u8]) -> bool {
    if payload.len() != canonical.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= payload.len(), payload.len() == canonical.len(),
            forall |position: int| 0 <= position < index ==>
                #[trigger] payload@[position] == canonical@[position],
        decreases payload.len() - index,
    ))]
    while index < payload.len() {
        if payload[index] != canonical[index] {
            return false;
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(payload@ =~= canonical@);
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    outbox_decimal_rule(text.spec_bytes(), result),
))]
pub fn outbox_decimal(text: &str) -> Option<u64> {
    let bytes = text.as_bytes();
    if bytes.is_empty() || bytes.len() > 19 || (bytes.len() > 1 && bytes[0] == b'0') {
        return None;
    }

    let mut offset = 0;
    let mut value = 0_u64;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant bytes@ == text.spec_bytes(), 1 <= bytes.len() <= 19,
            bytes.len() > 1 ==> bytes@[0] != b'0',
            offset <= bytes.len(),
            decimal_digits(bytes@, offset as int),
            decimal_prefixes_fit(bytes@, offset as int),
            value as int == decimal_prefix(bytes@.take(offset as int)),
            value <= i64::MAX,
        decreases bytes.len() - offset,
    ))]
    while offset < bytes.len() {
        let byte = bytes[offset];
        if !(b'0' <= byte && byte <= b'9') {
            return None;
        }
        let next = value as u128 * 10 + (byte - b'0') as u128;
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let prefix = bytes@.take(offset as int + 1);
            assert(prefix.drop_last() =~= bytes@.take(offset as int));
            assert(prefix.last() == bytes@[offset as int]);
            reveal_with_fuel(decimal_prefix, 2);
            assert(decimal_prefix(prefix) == next as int);
        }
        if next > i64::MAX as u128 {
            return None;
        }
        value = next as u64;
        offset += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(bytes@.take(offset as int) =~= bytes@);
    }
    Some(value)
}
