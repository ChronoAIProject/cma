#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The older record omits the Agent witness and the current one requires it.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures publication_record_version_rule(version, agent_present, result),
))]
pub fn record_version(version: i64, agent_present: bool) -> bool {
    matches!((version, agent_present), (1, false) | (2, true))
}

/// In BSON even an explicit null would add the Agent witness field to version one.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures publication_wire_version_rule(version, field_present, result),
))]
pub fn wire_version(version: Option<i64>, field_present: bool) -> bool {
    version != Some(1) || !field_present
}

/// Bind the original Head to both Agents and to the resulting conversation position.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures publication_build_binding_rule(current, next, head, result),
))]
pub fn build_binding(
    current: (&str, &str),
    next: (&str, &str, u64),
    head: (&str, &str, i64),
) -> bool {
    current.0 == next.0
        && current.0 == head.0
        && current.1 == head.1
        && next.1 == head.1
        && head.2 >= 0
        && head.2 as u64 == next.2
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BuildPositions {
    pub expected_revision: i64,
    pub expected_sequence: i64,
    pub first_sequence: i64,
    pub result_revision: i64,
}

/// Widen the original source position by one before encoding signed BSON coordinates.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures publication_build_positions_rule(revision, sequence, result_revision, result),
))]
pub fn build_positions(
    revision: u64,
    sequence: u64,
    result_revision: u64,
) -> Option<BuildPositions> {
    if revision > i64::MAX as u64
        || sequence >= i64::MAX as u64
        || result_revision > i64::MAX as u64
    {
        return None;
    }
    Some(BuildPositions {
        expected_revision: revision as i64,
        expected_sequence: sequence as i64,
        first_sequence: sequence as i64 + 1,
        result_revision: result_revision as i64,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Coordinates {
    pub expected_revision: i64,
    pub result_revision: i64,
    pub expected_sequence: i64,
    pub first: i64,
    pub last: i64,
    pub head_revision: i64,
    pub active_ordinal: i64,
    pub predecessor_present: bool,
}

/// Validate the retained range, revision order and predecessor presence.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures publication_record_coordinates_rule(record, maximum, result),
))]
pub fn record_coordinates(record: Coordinates, maximum: i64) -> bool {
    record.expected_revision >= 0
        && record.result_revision >= record.expected_revision
        && record.expected_sequence >= 0
        && record.last >= record.expected_sequence
        && record.last <= maximum
        && record.expected_sequence.checked_add(1) == Some(record.first)
        && record.last - record.expected_sequence <= 64
        && record.head_revision >= 1
        && record.active_ordinal >= 0
        && record.predecessor_present == (record.active_ordinal > 0)
}

/// Apply the on-disk widths to the original UTF-8 bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures publication_record_byte_width_rule(agent@, key@, appended_at@, result),
))]
pub fn record_text_bytes(agent: &[u8], key: &[u8], appended_at: &[u8]) -> bool {
    !agent.is_empty()
        && agent.len() <= 512
        && !key.is_empty()
        && key.len() <= 512
        && appended_at.len() <= 64
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Request<'a> {
    pub agent: &'a str,
    pub incarnation: &'a str,
    pub key: &'a str,
    pub fingerprint: &'a [u8],
    pub appended_at: &'a str,
}

/// Bind the original request only to the exact retained evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures publication_record_request_rule(stored, request, result),
))]
pub fn request_matches(stored: Request<'_>, request: Request<'_>) -> bool {
    stored.agent == request.agent
        && stored.incarnation == request.incarnation
        && stored.key == request.key
        && same_fingerprint(stored.fingerprint, request.fingerprint)
        && stored.appended_at == request.appended_at
}

/// Fingerprint contents match only when every byte is identical.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures publication_record_fingerprint_rule(left@, right@, result),
))]
pub fn same_fingerprint(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= left.len(), left.len() == right.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] left@[i] == right@[i],
        decreases left.len() - index,
    ))]
    while index < left.len() {
        if left[index] != right[index] {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DigestDomain {
    Result,
    Request,
    Agent,
}

/// Separate the three fixed publication digest frames.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures publication_digest_domain_rule(domain, result@),
))]
pub fn digest_domain(domain: DigestDomain) -> &'static [u8] {
    match domain {
        DigestDomain::Result => b"cma.agent-log.publication-result.v1\0",
        DigestDomain::Request => b"cma.agent-log.publication-request.v1\0",
        DigestDomain::Agent => b"cma.agent-log.current-agent.v1\0",
    }
}
