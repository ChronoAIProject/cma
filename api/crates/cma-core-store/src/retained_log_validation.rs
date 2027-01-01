//! Join the checked predicates for persisted Agent log publication records.

use crate::agent_log_segments::publication::rules::{
    record_coordinates, record_text_bytes, record_version, Coordinates,
};
use crate::agent_log_storage::publication_admission::rules::{
    receipt_inputs_fit, receipt_valid, Stored,
};
use crate::rules::{lower_hex_64, segment_digest_shape};

#[cfg(verus_keep_ghost)]
use crate::agent_log_segments::publication::rules::{
    publication_record_byte_width_rule, publication_record_coordinates_rule,
    publication_record_version_rule,
};
#[cfg(verus_keep_ghost)]
use crate::agent_log_storage::publication_admission::rules::{
    exact_publication_receipt, publication_receipt_inputs,
};
#[cfg(verus_keep_ghost)]
use crate::rules::{lower_hex_rule, segment_digest_shape_rule};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retained_log_validation_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PublicationRecordChecks<'a> {
    pub version: i64,
    pub agent_digest: Option<(bool, usize)>,
    pub incarnation: &'a [u8],
    pub agent: &'a [u8],
    pub key: &'a [u8],
    pub appended_at: &'a [u8],
    pub fingerprint: (bool, usize),
    pub result_digest: (bool, usize),
    pub coordinates: Coordinates,
    pub previous_seal: Option<(bool, usize)>,
}

/// Require each field of the retained result, postponing identity construction
/// and timestamp parsing until their preceding field checks have succeeded.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    requires publication_observation_ready(identity), publication_observation_ready(parsed),
    ensures retained_publication_record_rule(record, maximum, identity, parsed, valid),
))]
pub fn retained_publication_record(
    record: PublicationRecordChecks<'_>,
    maximum: i64,
    identity: impl FnOnce() -> bool,
    parsed: impl FnOnce() -> bool,
) -> bool {
    record_version(record.version, record.agent_digest.is_some())
        && match record.agent_digest {
            Some((generic, bytes)) => segment_digest_shape(generic, bytes),
            None => true,
        }
        && lower_hex_64(record.incarnation)
        && record_text_bytes(record.agent, record.key, record.appended_at)
        && identity()
        && segment_digest_shape(record.fingerprint.0, record.fingerprint.1)
        && segment_digest_shape(record.result_digest.0, record.result_digest.1)
        && parsed()
        && record_coordinates(record.coordinates, maximum)
        && match record.previous_seal {
            Some((generic, bytes)) => segment_digest_shape(generic, bytes),
            None => true,
        }
}

/// Keep timestamp parsing behind the preflight of the actual retained record.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    requires admission_parser_ready(receipt, admitted_at, parse),
    ensures retained_admission_record_rule(receipt, admitted_at, parse, valid),
))]
pub fn retained_admission_record<'a>(
    receipt: &Stored<'a>,
    admitted_at: &'a str,
    parse: impl FnOnce(&'a str, &'a str) -> (bool, bool),
) -> bool {
    if !receipt_inputs_fit(receipt) {
        return false;
    }
    let (appended, admitted) = parse(receipt.request.appended_at, admitted_at);
    receipt_valid(receipt, appended, admitted)
}
