//! The authority fields and exact coordinates of an allocation event.

use crate::usage_outbox_rules::same_outbox_text;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("raw_allocation_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const FIELDS: [&str; 8] = [
    "document_schema_version",
    "record",
    "_id",
    "owner",
    "sandbox_id",
    "revision",
    "started_at",
    "ended_at",
];

#[cfg_attr(verus_keep_ghost, verus_spec(slot => ensures raw_allocation_field_rule(key, slot)))]
pub fn raw_allocation_field(key: &str) -> Option<usize> {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(FIELDS@[0]@ == raw_allocation_field_name(0));
        assert("document_schema_version".spec_bytes().len() == 23) by {
            reveal_strlit("document_schema_version");
            reveal_with_fuel(vstd::utf8::encode_utf8, 25);
            reveal(vstd::utf8::encode_scalar);
            assert("document_schema_version".spec_bytes().len() == 23) by (compute);
        }
        assert(FIELDS@[1]@ == raw_allocation_field_name(1));
        assert("record".spec_bytes().len() == 6) by {
            reveal_strlit("record");
            reveal_with_fuel(vstd::utf8::encode_utf8, 8);
            reveal(vstd::utf8::encode_scalar);
            assert("record".spec_bytes().len() == 6) by (compute);
        }
        assert(FIELDS@[2]@ == raw_allocation_field_name(2));
        assert("_id".spec_bytes().len() == 3) by {
            reveal_strlit("_id");
            reveal_with_fuel(vstd::utf8::encode_utf8, 5);
            reveal(vstd::utf8::encode_scalar);
            assert("_id".spec_bytes().len() == 3) by (compute);
        }
        assert(FIELDS@[3]@ == raw_allocation_field_name(3));
        assert("owner".spec_bytes().len() == 5) by {
            reveal_strlit("owner");
            reveal_with_fuel(vstd::utf8::encode_utf8, 7);
            reveal(vstd::utf8::encode_scalar);
            assert("owner".spec_bytes().len() == 5) by (compute);
        }
        assert(FIELDS@[4]@ == raw_allocation_field_name(4));
        assert("sandbox_id".spec_bytes().len() == 10) by {
            reveal_strlit("sandbox_id");
            reveal_with_fuel(vstd::utf8::encode_utf8, 12);
            reveal(vstd::utf8::encode_scalar);
            assert("sandbox_id".spec_bytes().len() == 10) by (compute);
        }
        assert(FIELDS@[5]@ == raw_allocation_field_name(5));
        assert("revision".spec_bytes().len() == 8) by {
            reveal_strlit("revision");
            reveal_with_fuel(vstd::utf8::encode_utf8, 10);
            reveal(vstd::utf8::encode_scalar);
            assert("revision".spec_bytes().len() == 8) by (compute);
        }
        assert(FIELDS@[6]@ == raw_allocation_field_name(6));
        assert("started_at".spec_bytes().len() == 10) by {
            reveal_strlit("started_at");
            reveal_with_fuel(vstd::utf8::encode_utf8, 12);
            reveal(vstd::utf8::encode_scalar);
            assert("started_at".spec_bytes().len() == 10) by (compute);
        }
        assert(FIELDS@[7]@ == raw_allocation_field_name(7));
        assert("ended_at".spec_bytes().len() == 8) by {
            reveal_strlit("ended_at");
            reveal_with_fuel(vstd::utf8::encode_utf8, 10);
            reveal(vstd::utf8::encode_scalar);
            assert("ended_at".spec_bytes().len() == 8) by (compute);
        }
    }
    match key.as_bytes().len() {
        23 if key == FIELDS[0] => Some(0),
        6 if key == FIELDS[1] => Some(1),
        3 if key == FIELDS[2] => Some(2),
        5 if key == FIELDS[3] => Some(3),
        10 if key == FIELDS[4] => Some(4),
        8 if key == FIELDS[5] => Some(5),
        10 if key == FIELDS[6] => Some(6),
        8 if key == FIELDS[7] => Some(7),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(retained => ensures
    raw_allocation_insert_rule(previous, incoming, retained)
))]
pub fn raw_allocation_insert<T>(previous: &Option<T>, incoming: T) -> Option<T> {
    if previous.is_some() {
        None
    } else {
        Some(incoming)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures
    raw_allocation_schema_rule(version, expected, accepted)
))]
pub fn raw_allocation_schema(version: Option<i64>, expected: i64) -> bool {
    version == Some(expected)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AllocationEventIdentity<'a> {
    pub id: &'a str,
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub revision: u64,
    pub started_at: u64,
    pub ended_at: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RawAllocationIdentity<'a> {
    pub id: Option<&'a str>,
    pub owner: Option<&'a str>,
    pub sandbox: Option<&'a str>,
    pub revision: Option<i64>,
    pub started_at: Option<i64>,
    pub ended_at: Option<i64>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures
    raw_allocation_identity_rule(record, envelope, matches)
))]
pub fn raw_allocation_identity(
    record: &AllocationEventIdentity<'_>,
    envelope: &RawAllocationIdentity<'_>,
) -> bool {
    record.revision <= i64::MAX as u64
        && record.started_at <= i64::MAX as u64
        && record.ended_at <= i64::MAX as u64
        && envelope.revision == Some(record.revision as i64)
        && envelope.started_at == Some(record.started_at as i64)
        && envelope.ended_at == Some(record.ended_at as i64)
        && same_outbox_text(envelope.id, Some(record.id))
        && same_outbox_text(envelope.owner, Some(record.owner))
        && same_outbox_text(envelope.sandbox, Some(record.sandbox))
}
