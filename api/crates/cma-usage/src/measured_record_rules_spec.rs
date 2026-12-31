use crate::sandbox_metrics::measured_evidence::measured_batch_scope::digest_text_rule;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn measured_schema_current_rule(version: i64) -> bool {
    version == 1
}

pub open spec fn measured_schema_version_rule(version: Option<i64>, result: bool) -> bool {
    result <==> version == Some(1)
}

pub open spec fn measured_id_byte(index: int, byte: u8) -> bool {
    if index == 8 || index == 13 || index == 18 || index == 23 {
        byte == b'-'
    } else {
        (b'0' <= byte <= b'9' || b'a' <= byte <= b'f') && (index == 14 ==> byte == b'4')
    }
}

pub open spec fn measured_id_rule(bytes: Seq<u8>, accepted: bool) -> bool {
    accepted <==> bytes.len() == 36
        && (forall |index: int| 0 <= index < bytes.len() ==> measured_id_byte(index, #[trigger] bytes[index]))
}

pub open spec fn measured_hex_nibble(nibble: u8) -> u8 {
    if nibble < 10 { (b'0' + nibble) as u8 } else { (b'a' + (nibble - 10)) as u8 }
}

pub open spec fn measured_nibble_rule(nibble: u8, result: u8) -> bool {
    result == measured_hex_nibble(nibble)
}

pub open spec fn hex_pair(key: Seq<u8>, index: int, byte: u8) -> bool {
    key[7 + 2 * index] == measured_hex_nibble((byte / 16) as u8)
        && key[8 + 2 * index] == measured_hex_nibble((byte % 16) as u8)
}

pub open spec fn measured_key_rule(key: Seq<u8>, namespace: Seq<u8>, source: Seq<u8>, equal: bool) -> bool {
    let source_start = 8 + 2 * namespace.len() as int;
    equal <==> {
        &&& key.len() == source_start + source.len()
        &&& key[0] == b's' && key[1] == b't' && key[2] == b'r'
            && key[3] == b'e' && key[4] == b'a' && key[5] == b'm' && key[6] == b'/'
        &&& key[source_start - 1] == b'/'
        &&& forall |i: int| 0 <= i < namespace.len() ==> hex_pair(key, i, #[trigger] namespace[i])
        &&& forall |i: int| 0 <= i < source.len() ==> key[source_start + i] == #[trigger] source[i]
    }
}

pub open spec fn measured_stream_rule(
    stored_key: &str, fields: &MeasuredStreamFields<'_>, accepted: bool,
) -> bool {
    let prior = match fields.previous {
        Some(value) => fields.sequence > 0 && digest_text_rule(value.spec_bytes(), true),
        None => fields.sequence == 0,
    };
    accepted <==> measured_key_rule(stored_key.spec_bytes(), fields.namespace.spec_bytes(), fields.source.spec_bytes(), true)
        && 0 < fields.namespace@.len() && 0 < fields.owner@.len()
        && 0 < fields.issuer@.len() && 0 < fields.sandbox@.len()
        && measured_id_rule(fields.id.spec_bytes(), true)
        && measured_id_rule(fields.source.spec_bytes(), true)
        && measured_id_rule(fields.epoch.spec_bytes(), true)
        && fields.tracking <= fields.capture <= fields.replay <= fields.next
        && fields.capture % 60 == 0 && fields.replay % 60 == 0 && fields.next % 60 == 0
        && fields.next <= i64::MAX / 1000 - 60
        && fields.sequence <= i64::MAX && prior
}

}
