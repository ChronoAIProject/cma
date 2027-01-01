//! Retained integrity bounds and quarantine write inputs.

use crate::rules::segment_digest_shape;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("legacy_integrity_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(size => ensures legacy_integrity_byte_count(value, size)))]
pub fn encoded_byte_count(value: u64) -> Option<usize> {
    if value <= usize::MAX as u64 {
        Some(value as usize)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AfterHead<'a> {
    pub identity: (&'static str, &'a str),
    pub sequence: Option<(&'static str, &'static str, i64)>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures legacy_integrity_after_head(agent_id, head, plan)))]
pub fn after_head(agent_id: &str, head: Option<i64>) -> AfterHead<'_> {
    AfterHead {
        identity: ("agent_id", agent_id),
        sequence: match head {
            Some(head) => Some(("seq", "$gt", head)),
            None => None,
        },
    }
}

/// The original Agent incarnation and minimum head observed by the failed audit.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LegacyQuarantine<'a> {
    pub agent_id: &'a str,
    pub creation_key: &'a str,
    pub creation_fingerprint: &'a str,
    pub created_at: &'a str,
    pub workspace_id: &'a str,
    pub observed_head: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const QUARANTINE_FIELD: &str = "agent_log_integrity_quarantine_v1";

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct QuarantineWrite<'a> {
    pub identity: (&'static str, &'a str),
    pub creation_key: (&'static str, &'a str),
    pub creation_fingerprint: (&'static str, &'a str),
    pub created_at: (&'static str, &'a str),
    pub workspace: (&'static str, &'a str),
    pub minimum_head: (&'static str, &'static str, i64),
    pub update: &'static str,
    pub quarantine: &'static str,
    pub format: (&'static str, i64),
    pub reason: (&'static str, &'static str),
    pub observed: (&'static str, i64),
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures legacy_integrity_quarantine(observation, plan)))]
pub fn quarantine_write<'a>(observation: LegacyQuarantine<'a>) -> QuarantineWrite<'a> {
    QuarantineWrite {
        identity: ("_id", observation.agent_id),
        creation_key: ("record.creation_key", observation.creation_key),
        creation_fingerprint: (
            "record.creation_fingerprint",
            observation.creation_fingerprint,
        ),
        created_at: ("record.created_at", observation.created_at),
        workspace: ("record.workspace_id", observation.workspace_id),
        minimum_head: ("last_seq", "$gte", observation.observed_head),
        update: "$set",
        quarantine: QUARANTINE_FIELD,
        format: ("format", crate::agent_log_reader_rules::INTEGRITY_FORMAT),
        reason: ("reason", "integrity_validation_failed"),
        observed: ("observed_head", observation.observed_head),
    }
}

/// A stored hash by its BSON type.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StoredHash<'a> {
    Missing,
    Binary { generic: bool, bytes: &'a [u8] },
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HashRefusal {
    Missing,
    NotBinary,
    Shape,
}

/// Only a complete generic digest is a hash. Each refusal keeps its own reason.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_integrity_hash(stored, result)))]
pub fn integrity_hash(stored: StoredHash<'_>) -> Result<&[u8], HashRefusal> {
    match stored {
        StoredHash::Missing => Err(HashRefusal::Missing),
        StoredHash::Other => Err(HashRefusal::NotBinary),
        StoredHash::Binary { generic, bytes } => {
            if segment_digest_shape(generic, bytes.len()) {
                Ok(bytes)
            } else {
                Err(HashRefusal::Shape)
            }
        }
    }
}
