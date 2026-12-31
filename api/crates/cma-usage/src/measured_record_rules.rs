use crate::sandbox_metrics::measured_evidence::measured_batch_scope::digest_text;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_record_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures measured_schema_current_rule(result)))]
pub fn current_measured_schema() -> i64 {
    1
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures measured_schema_version_rule(version, result)))]
pub fn measured_schema_version(version: Option<i64>) -> bool {
    version == Some(current_measured_schema())
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures measured_id_rule(value.spec_bytes(), result)
))]
pub fn measured_id(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant bytes@ == value.spec_bytes(), bytes.len() == 36, index <= 36,
            forall |i: int| 0 <= i < index ==> measured_id_byte(i, #[trigger] bytes@[i]),
        decreases 36 - index
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        let valid = match index {
            8 | 13 | 18 | 23 => byte == b'-',
            14 => byte == b'4',
            _ => matches!(byte, b'0'..=b'9' | b'a'..=b'f'),
        };
        if !valid {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires nibble < 16
    ensures measured_nibble_rule(nibble, result)
))]
pub fn hex_nibble(nibble: u8) -> u8 {
    if nibble < 10 {
        b'0' + nibble
    } else {
        b'a' + (nibble - 10)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(equal =>
    ensures measured_key_rule(key.spec_bytes(), namespace.spec_bytes(), source.spec_bytes(), equal)
))]
pub fn measured_key_matches(key: &str, namespace: &str, source: &str) -> bool {
    let key_bytes = key.as_bytes();
    let namespace_bytes = namespace.as_bytes();
    let source_bytes = source.as_bytes();
    let key_length = key_bytes.len();
    let Some(encoded_length) = namespace_bytes.len().checked_mul(2) else {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(key.spec_bytes().len() == key_length);
            assert(namespace.spec_bytes().len() * 2 > usize::MAX);
        }
        return false;
    };
    let Some(source_start) = encoded_length.checked_add(8) else {
        return false;
    };
    if key_length.checked_sub(source_start) != Some(source_bytes.len())
        || key_bytes[0] != b's'
        || key_bytes[1] != b't'
        || key_bytes[2] != b'r'
        || key_bytes[3] != b'e'
        || key_bytes[4] != b'a'
        || key_bytes[5] != b'm'
        || key_bytes[6] != b'/'
        || key_bytes[source_start - 1] != b'/'
    {
        return false;
    }

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            key_bytes@ == key.spec_bytes(), namespace_bytes@ == namespace.spec_bytes(),
            index <= namespace_bytes.len(),
            source_start as int == 8 + 2 * namespace_bytes.len(),
            source_start <= key_bytes.len(),
            forall |i: int| 0 <= i < index ==> hex_pair(key_bytes@, i, #[trigger] namespace_bytes@[i]),
        decreases namespace_bytes.len() - index
    ))]
    while index < namespace_bytes.len() {
        let byte = namespace_bytes[index];
        let first = 7 + 2 * index;
        if key_bytes[first] != hex_nibble(byte / 16)
            || key_bytes[first + 1] != hex_nibble(byte % 16)
        {
            return false;
        }
        index += 1;
    }

    index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            key_bytes@ == key.spec_bytes(), source_bytes@ == source.spec_bytes(),
            source_start as int == 8 + 2 * namespace.spec_bytes().len(),
            source_start as int + source_bytes.len() == key_bytes.len(),
            index <= source_bytes.len(),
            forall |i: int| 0 <= i < index ==> key_bytes@[source_start as int + i] == #[trigger] source_bytes@[i],
        decreases source_bytes.len() - index
    ))]
    while index < source_bytes.len() {
        if key_bytes[source_start + index] != source_bytes[index] {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredStreamFields<'a> {
    pub id: &'a str,
    pub source: &'a str,
    pub epoch: &'a str,
    pub namespace: &'a str,
    pub owner: &'a str,
    pub issuer: &'a str,
    pub sandbox: &'a str,
    pub tracking: u64,
    pub capture: u64,
    pub next: u64,
    pub replay: u64,
    pub sequence: u64,
    pub previous: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures measured_stream_rule(stored_key, fields, accepted)
))]
pub fn measured_stream_admitted(stored_key: &str, fields: &MeasuredStreamFields<'_>) -> bool {
    if !measured_key_matches(stored_key, fields.namespace, fields.source)
        || !measured_id(fields.id)
        || !measured_id(fields.source)
        || !measured_id(fields.epoch)
        || fields.namespace.is_empty()
        || fields.owner.is_empty()
        || fields.issuer.is_empty()
        || fields.sandbox.is_empty()
        || fields.tracking > fields.capture
        || !fields.capture.is_multiple_of(60)
        || !fields.next.is_multiple_of(60)
        || !fields.replay.is_multiple_of(60)
        || fields.next < fields.capture
        || fields.replay < fields.capture
        || fields.replay > fields.next
        || fields.sequence > i64::MAX as u64
        || fields.next > i64::MAX as u64 / 1000 - 60
        || (fields.sequence == 0) != fields.previous.is_none()
    {
        return false;
    }
    match fields.previous {
        Some(value) => digest_text(value.as_bytes()),
        None => true,
    }
}
