//! The one Agent write of a publication: its own fields and its guard.
use crate::{
    agent_log_segments::writer_plan::rollover::SourceFormat,
    agent_log_storage::legacy_integrity_rules::QUARANTINE_FIELD,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("fields_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const LOG_FIELD_PREFIX: [u8; 10] = [b'a', b'g', b'e', b'n', b't', b'_', b'l', b'o', b'g', b'_'];

/// The length of the first part of a dotted field name.
#[cfg_attr(verus_keep_ghost, verus_spec(base => ensures publication_field_base_rule(name, base)))]
pub fn field_base(name: &str) -> usize {
    let bytes = name.as_bytes();
    let mut base = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant base <= bytes.len(), bytes@ == name.spec_bytes(),
            forall |i: int| 0 <= i < base ==> #[trigger] bytes@[i] != b'.',
        decreases bytes.len() - base,
    ))]
    while base < bytes.len() {
        if bytes[base] == b'.' {
            return base;
        }
        base += 1;
    }
    base
}

#[cfg_attr(verus_keep_ghost, verus_spec(own => ensures log_field_prefix(name.spec_bytes(), own)))]
pub fn names_log_field(name: &str) -> bool {
    let bytes = name.as_bytes();
    let prefix = &LOG_FIELD_PREFIX;
    if bytes.len() < prefix.len() {
        return false;
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant prefix.len() <= bytes.len(), bytes@ == name.spec_bytes(), prefix@ == LOG_FIELD_PREFIX@,
            forall |i: int| 0 <= i < index ==> #[trigger] prefix@[i] == bytes@[i],
    ))]
    for index in 0..prefix.len() {
        if bytes[index] != prefix[index] {
            return false;
        }
    }
    true
}

/// A caller may not write what the publication owns, nor a part of an Agent field.
/// `derived` is the Agent field with the same first part.
#[cfg_attr(verus_keep_ghost, verus_spec(reserved =>
    ensures publication_reserved_field_rule(name, derived, reserved),
))]
pub fn reserved_field<T>(name: &str, derived: Option<&T>) -> bool {
    let bytes = name.as_bytes();
    let operator = !bytes.is_empty() && bytes[0] == b'$';
    name == "_id"
        || name == "document_schema_version"
        || operator
        || names_log_field(name)
        || (derived.is_some() && field_base(name) < bytes.len())
}

/// A supplied value must agree. An absent one is filled in by the publication.
#[cfg_attr(verus_keep_ghost, verus_spec(agrees =>
    requires forall |left: &'a T, right: &'a T| #[trigger] equal.requires((left, right)),
        supplied matches Some(supplied) ==> crate::rules::single_answer(equal, (supplied, expected)),
    ensures publication_supplied_field_rule(supplied, expected, equal, agrees),
))]
pub fn supplied_field_agrees<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    supplied: Option<&'a T>,
    expected: &'a T,
    equal: F,
) -> bool {
    match supplied {
        Some(supplied) => equal(supplied, expected),
        None => true,
    }
}

/// The four fields that say how an Agent's log is stored. `None` means that the field is absent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LogEnvelope<'a> {
    pub version: (&'static str, i64),
    pub format: (&'static str, Option<&'static str>),
    pub incarnation: (&'static str, Option<&'a str>),
    pub head: (&'static str, Option<i64>),
}

/// A legacy row has no log fields. A segmented one names its log and head.
#[cfg_attr(verus_keep_ghost, verus_spec(envelope =>
    ensures publication_envelope_rule(source, incarnation, head, envelope),
))]
pub fn log_envelope(source: SourceFormat, incarnation: &str, head: i64) -> LogEnvelope<'_> {
    let segmented = matches!(source, SourceFormat::Segmented);
    LogEnvelope {
        version: ("document_schema_version", if segmented { 2 } else { 1 }),
        format: (
            "agent_log_format",
            if segmented {
                Some("segmented_v1")
            } else {
                None
            },
        ),
        incarnation: (
            "agent_log_incarnation",
            if segmented { Some(incarnation) } else { None },
        ),
        head: (
            "agent_log_head_revision",
            if segmented { Some(head) } else { None },
        ),
    }
}

/// The captured Agent as its row stores it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CapturedAgent<'a> {
    pub id: &'a str,
    pub revision: i64,
    pub last: i64,
    pub generation: Option<i64>,
    pub conversation: Option<&'a str>,
    pub status: &'a str,
    pub creation: [&'a str; 3],
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub workspace: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AgentGuard<'a> {
    pub id: (&'static str, &'a str),
    pub positions: [(&'static str, i64); 4],
    pub generation: (&'static str, Option<i64>),
    pub conversation: (&'static str, Option<&'a str>),
    pub names: [(&'static str, &'a str); 7],
    pub absent: [&'static str; 3],
}

/// The write applies only to the captured, unsealed and not quarantined Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(guard => ensures publication_agent_guard_rule(captured, guard)))]
pub fn agent_guard(captured: CapturedAgent<'_>) -> AgentGuard<'_> {
    AgentGuard {
        id: ("_id", captured.id),
        positions: [
            ("revision", captured.revision),
            ("record.revision", captured.revision),
            ("last_seq", captured.last),
            ("record.conversation.last_seq", captured.last),
        ],
        generation: (
            "record.conversation.runtime_generation",
            captured.generation,
        ),
        conversation: ("record.conversation.conversation_id", captured.conversation),
        names: [
            ("status", captured.status),
            ("creation_key", captured.creation[0]),
            ("creation_fingerprint", captured.creation[1]),
            ("record.created_at", captured.creation[2]),
            ("owner", captured.owner),
            ("sandbox_id", captured.sandbox),
            ("workspace_id", captured.workspace),
        ],
        absent: [
            "channel_history_seal",
            "channel_reuse_cleanup_execution",
            QUARANTINE_FIELD,
        ],
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WriteFailure {
    Conflict,
    Driver,
}

/// A duplicate key is a conflict only while the commit result is not in question.
#[cfg_attr(verus_keep_ghost, verus_spec(failure =>
    ensures agent_log_write_failure_rule(unresolved, duplicate, failure),
))]
pub fn write_failure(unresolved: bool, duplicate: bool) -> WriteFailure {
    if duplicate && !unresolved {
        WriteFailure::Conflict
    } else {
        WriteFailure::Driver
    }
}

/// A publication that holds a preparation permit consumes it itself and is never queued.
#[cfg_attr(verus_keep_ghost, verus_spec(queued => ensures publication_queued_write_rule(permit, queued)))]
pub fn queues_writes<P>(permit: Option<&P>) -> bool {
    permit.is_none()
}

/// Where the four planned log fields are written.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FieldPlace {
    NextRow,
    Guard,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FieldTerm<T> {
    Value(T),
    Omitted,
    MustBeAbsent,
}

/// Rule — A planned value is written as it is. Without one the next row has no field, and the guard requires that the stored row has none.
#[cfg_attr(verus_keep_ghost, verus_spec(term => ensures publication_field_term_rule(place, planned, term)))]
pub fn field_term<T>(place: FieldPlace, planned: Option<T>) -> FieldTerm<T> {
    match (planned, place) {
        (Some(value), _) => FieldTerm::Value(value),
        (None, FieldPlace::NextRow) => FieldTerm::Omitted,
        (None, FieldPlace::Guard) => FieldTerm::MustBeAbsent,
    }
}
