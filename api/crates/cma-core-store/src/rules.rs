#![allow(
    clippy::result_unit_err,
    reason = "The adapters render these refusals in their existing store error types"
)]

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

use cma_sandbox_domain::{
    lease::ActiveOpLease,
    status::{AgentStatus, WorkspaceStatus, WorktreeStatus},
};

use runtime_proofs::*;

mod runtime_proofs {
    #[allow(unused_macros)]
    macro_rules! proof {
        ($($step:tt)*) => {};
    }
    pub(super) use proof;
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_PAGE_ROWS: u32 = 256;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_PAGE_BYTES: usize = 4 * 1024 * 1024;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageRefusal {
    Bytes,
    Rows,
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures page_limit_rule(limit, valid)))]
pub fn page_limit(limit: u32) -> bool {
    limit != 0 && limit <= MAX_PAGE_ROWS
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures transaction_page_limit_rule(limit, result)))]
pub fn transaction_page_limit(limit: u32) -> Result<(), ()> {
    if page_limit(limit) {
        Ok(())
    } else {
        Err(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures page_addition_rule(bytes, size, rows, limit, result)))]
pub fn page_addition(
    bytes: usize,
    size: usize,
    rows: usize,
    limit: u32,
) -> Result<usize, PageRefusal> {
    let Some(total) = bytes.checked_add(size) else {
        return Err(PageRefusal::Bytes);
    };
    if total > MAX_PAGE_BYTES {
        return Err(PageRefusal::Bytes);
    }
    if rows >= limit as usize {
        return Err(PageRefusal::Rows);
    }
    Ok(total)
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures consecutive_rule(before, after, valid)))]
pub fn consecutive(before: i64, after: i64) -> bool {
    before.checked_add(1) == Some(after)
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures exact_total_rule(previous, added, total, valid)))]
pub fn exact_total(previous: i64, added: i64, total: i64) -> bool {
    previous.checked_add(added) == Some(total)
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures range_count_rule(first, last, count, valid)))]
pub fn range_count(first: i64, last: i64, count: i64) -> bool {
    match last.checked_sub(first) {
        Some(span) => consecutive(span, count),
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures lower_hex_rule(bytes@, valid)))]
pub fn lower_hex_64(bytes: &[u8]) -> bool {
    if bytes.len() != 64 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= bytes.len(), bytes.len() == 64,
            forall |i: int| 0 <= i < index ==> lower_hex_digit(bytes@[i]),
        decreases bytes.len() - index
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if !matches!(byte, b'0'..=b'9' | b'a'..=b'f') {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(window => ensures leaf_window_rule(offset, length, window)))]
pub fn leaf_window(offset: i64, length: usize) -> Option<(usize, usize)> {
    if offset < 0 || offset as u64 > usize::MAX as u64 {
        return None;
    }
    let start = (offset as usize).checked_mul(32)?;
    let end = start.checked_add(32)?;
    if end <= length {
        Some((start, end))
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures leaf_bytes_rule(leaves@, offset, actual@, result)))]
pub fn check_leaf_bytes(leaves: &[u8], offset: i64, actual: &[u8]) -> Result<(), ()> {
    let Some((start, end)) = leaf_window(offset, leaves.len()) else {
        return Err(());
    };
    if actual.len() != end - start {
        return Err(());
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant start as int == offset as int * 32, offset >= 0, end <= leaves.len(),
            start + 32 == end, actual.len() == 32, index <= actual.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] actual[i] == leaves[start as int + i],
        decreases actual.len() - index
    ))]
    while index < actual.len() {
        if actual[index] != leaves[start + index] {
            return Err(());
        }
        index += 1;
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvelopeMode {
    Legacy,
    Segmented,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvelopeRefusal {
    Unsupported,
    MixedLegacy,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures envelope_mode_rule(version, has_segment_fields, result)))]
pub fn envelope_mode(
    version: Option<i64>,
    has_segment_fields: bool,
) -> Result<EnvelopeMode, EnvelopeRefusal> {
    match version {
        Some(1) if has_segment_fields => Err(EnvelopeRefusal::MixedLegacy),
        Some(1) => Ok(EnvelopeMode::Legacy),
        Some(2) => Ok(EnvelopeMode::Segmented),
        _ => Err(EnvelopeRefusal::Unsupported),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) const SEGMENT_READER: &str = "agent_log_segments_v1";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) const SEGMENT_MIGRATION: &str = "2026-11-05-am-log-segment-readers-v1";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) const SEGMENT_MAX_SEQUENCE: i64 = 9_007_199_254_740_991;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) const SEGMENT_MAX_ENTRIES: i64 = 10_128;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) const SEGMENT_DIGEST_VERSION: &str = "sha256_raw_bson_v1";

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SegmentRecord<'a> {
    pub format: i64,
    pub agent_bytes: usize,
    pub incarnation: &'a [u8],
    pub ordinal: i64,
    pub first: i64,
    pub last: i64,
    pub entries: i64,
    pub bytes: i64,
    pub total_entries: i64,
    pub total_bytes: i64,
    pub predecessor: Option<bool>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures segment_record_rule(record, max_bytes, result)))]
pub fn segment_record(record: SegmentRecord<'_>, max_bytes: i64) -> Result<(), ()> {
    if record.format != 1
        || record.agent_bytes == 0
        || record.agent_bytes > 512
        || !lower_hex_64(record.incarnation)
        || record.ordinal < 0
        || record.first < 1
        || record.ordinal >= record.first
        || record.last > SEGMENT_MAX_SEQUENCE
        || !range_count(record.first, record.last, record.entries)
        || record.entries < 0
        || record.entries > SEGMENT_MAX_ENTRIES
        || record.bytes < 0
        || record.bytes > max_bytes
        || record.total_entries != record.last
        || record.total_bytes < record.bytes
        || !segment_predecessor(record.ordinal, record.predecessor)
        || (record.ordinal == 0 && (record.first != 1 || record.total_bytes != record.bytes))
    {
        Err(())
    } else {
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct HeadRecord<'a> {
    pub segment: SegmentRecord<'a>,
    pub revision: i64,
    pub projection_format: i64,
    pub evidence_generation_bytes: usize,
    pub projection_through: i64,
    pub migration: &'a str,
    pub reader: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures head_record_rule(head, max_bytes, result)))]
pub fn head_record(head: HeadRecord<'_>, max_bytes: i64) -> Result<(), ()> {
    segment_record(head.segment, max_bytes)?;
    if head.revision < 1
        || head.segment.last < 0
        || (head.segment.entries == 0) != (head.segment.bytes == 0)
        || head.projection_format != 1
        || head.evidence_generation_bytes == 0
        || head.evidence_generation_bytes > 160
        || head.projection_through != head.segment.last
        || head.migration != SEGMENT_MIGRATION
        || head.reader != SEGMENT_READER
    {
        Err(())
    } else {
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SealRecord<'a> {
    pub segment: SegmentRecord<'a>,
    pub generic_leaves: bool,
    pub leaf_bytes: usize,
    pub digest_version: &'a str,
    pub storage_kind: &'a str,
    pub source_format: &'a str,
    pub operation_bytes: usize,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures seal_record_rule(seal, max_bytes, result)))]
pub fn seal_record(seal: SealRecord<'_>, max_bytes: i64) -> Result<(), ()> {
    segment_record(seal.segment, max_bytes)?;
    if seal.segment.entries == 0
        || seal.segment.bytes == 0
        || !seal.generic_leaves
        || seal.leaf_bytes as u128 != seal.segment.entries as u128 * 32
        || seal.digest_version != SEGMENT_DIGEST_VERSION
        || seal.storage_kind != "mongo"
        || (seal.source_format != "legacy_v1" && seal.source_format != SEGMENTED_FORMAT)
        || seal.operation_bytes == 0
        || seal.operation_bytes > 512
    {
        Err(())
    } else {
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(parts => ensures seal_identity_parts_rule(agent, incarnation, ordinal, parts)))]
pub fn seal_identity_parts<'a>(
    agent: &'a str,
    incarnation: &'a str,
    ordinal: i64,
) -> (&'a str, &'a str, i64) {
    (agent, incarnation, ordinal)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) const SEGMENTED_FORMAT: &str = "segmented_v1";

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures segmented_fields_rule(format, incarnation@, revision, result)))]
pub fn segmented_fields(format: Option<&str>, incarnation: &[u8], revision: i64) -> Result<(), ()> {
    retained_text(format, SEGMENTED_FORMAT)?;
    if lower_hex_64(incarnation) && revision >= 1 {
        Ok(())
    } else {
        Err(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_version_rule(value, result)))]
pub fn binding_version_result(value: Option<i64>) -> Result<i64, &'static str> {
    match value {
        Some(version) => Ok(version),
        None => Err("binding version exceeds the BSON integer range"),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(known => ensures agent_version_rule(version, known)))]
pub fn known_agent_version(version: Option<i64>) -> bool {
    matches!(version, Some(1 | 2))
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures segment_digest_shape_rule(generic, bytes, valid)))]
pub fn segment_digest_shape(generic: bool, bytes: usize) -> bool {
    generic && bytes == 32
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures segment_predecessor_rule(ordinal, predecessor, valid)))]
pub fn segment_predecessor(ordinal: i64, predecessor: Option<bool>) -> bool {
    match predecessor {
        None => ordinal == 0,
        Some(digest_valid) => digest_valid && ordinal > 0,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SegmentEnd<'a> {
    pub agent: &'a str,
    pub incarnation: &'a str,
    pub ordinal: i64,
    pub last_sequence: i64,
    pub prefix_bytes: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SegmentStart<'a> {
    pub agent: &'a str,
    pub incarnation: &'a str,
    pub ordinal: i64,
    pub first_sequence: i64,
    pub segment_bytes: i64,
    pub prefix_bytes: i64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(linked =>
    requires adjacent_segments(previous, next) ==> answers_one_result(predecessor_matches),
    ensures segment_link_rule(previous, next, predecessor_matches, linked)
))]
pub fn segment_link(
    previous: SegmentEnd<'_>,
    next: SegmentStart<'_>,
    predecessor_matches: impl FnOnce() -> bool,
) -> bool {
    next.agent == previous.agent
        && next.incarnation == previous.incarnation
        && consecutive(previous.ordinal, next.ordinal)
        && consecutive(previous.last_sequence, next.first_sequence)
        && predecessor_matches()
        && exact_total(previous.prefix_bytes, next.segment_bytes, next.prefix_bytes)
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures title_eligibility_rule(settled, next_at, now, valid)))]
pub fn title_eligible(settled: bool, next_at: Option<i64>, now: i64) -> bool {
    !settled
        && match next_at {
            Some(next) => next <= now,
            None => true,
        }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_count_rule(raw, max, result)))]
pub fn title_attempts(raw: i64, max: u32) -> Option<u32> {
    if raw < 0 || raw > max as i64 {
        return None;
    }
    Some(raw as u32)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures increment_attempt_rule(attempt, result)))]
pub fn increment_attempt(attempt: u32) -> u32 {
    attempt.saturating_add(1)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => requires attempt > 0, ensures admission_delay_rule(attempt, seed, result)))]
pub fn admission_delay(attempt: u32, seed: u64) -> u64 {
    let base = match attempt {
        1 => 5,
        2 => 10,
        3 => 20,
        4 => 40,
        _ => 80,
    };
    proof! { reveal_with_fuel(pow, 5); }
    base + rotated_low_bits(attempt, seed)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures five_rotated_bits(attempt, seed, result)))]
pub fn rotated_low_bits(attempt: u32, seed: u64) -> u64 {
    let offset = (attempt % 64) as u64;
    let rotated = if offset == 0 {
        seed
    } else {
        ((seed & 31) << offset) | (seed >> (64 - offset))
    };
    let result = rotated & 31;
    proof! {
        assert(result < 32) by(bit_vector) requires result == rotated & 31;
        assert forall |i: u64| i < 5 implies #[trigger] bit_at(result, i)
            == bit_at(seed, rotated_source(attempt, i)) by {
            let source = rotated_source(attempt, i);
            assert(source == if i >= offset {
                (i - offset) as u64
            } else {
                (64 + i - offset) as u64
            });
            if offset == 0 {
                assert(bit_at(result, i) == bit_at(seed, i)) by(bit_vector)
                    requires i < 5, result == seed & 31;
            } else if i >= offset {
                assert(bit_at(result, i) == bit_at(seed, source)) by(bit_vector)
                    requires offset > 0, offset < 64, i < 5, i >= offset,
                        source == i - offset,
                        result == (((seed & 31) << offset) | (seed >> ((64 - offset) as u64))) & 31;
            } else {
                assert(bit_at(result, i) == bit_at(seed, source)) by(bit_vector)
                    requires offset > 0, offset < 64, i < 5, i < offset,
                        source == 64 + i - offset,
                        result == (((seed & 31) << offset) | (seed >> ((64 - offset) as u64))) & 31;
            }
        }
    }
    result
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommitObservation<T> {
    Acknowledged,
    Rejected,
    Ambiguous(Option<T>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommitPlan<T> {
    Committed,
    NotCommitted,
    Unknown,
    ReadSnapshotAt(T),
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures commit_plan_rule(observation, plan)))]
pub fn commit_plan<T>(observation: CommitObservation<T>) -> CommitPlan<T> {
    match observation {
        CommitObservation::Acknowledged => CommitPlan::Committed,
        CommitObservation::Rejected => CommitPlan::NotCommitted,
        CommitObservation::Ambiguous(Some(at)) => CommitPlan::ReadSnapshotAt(at),
        CommitObservation::Ambiguous(None) => CommitPlan::Unknown,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures complete_census_rule(rows, distinct, expected, all_expected, valid)))]
pub fn complete_census(rows: usize, distinct: usize, expected: usize, all_expected: bool) -> bool {
    rows == distinct && distinct == expected && all_expected
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CommitReceipt<'a> {
    pub manifest: &'a str,
    pub custody: &'a str,
    pub verification: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(confirmed => ensures commit_evidence_rule(expected, observed, confirmed)))]
pub fn confirms_archive_commit(
    expected: Option<CommitReceipt<'_>>,
    observed: Option<CommitReceipt<'_>>,
) -> bool {
    let Some(expected) = expected else {
        return true;
    };
    let Some(observed) = observed else {
        return false;
    };
    expected.manifest == observed.manifest
        && expected.custody == observed.custody
        && expected.verification == observed.verification
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures exclusion_window_rule(qualified, expires, now, accepted)))]
pub fn exclusion_window(qualified: u64, expires: u64, now: u64) -> bool {
    qualified <= now && now < expires && expires - qualified <= 86_400
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ArchiveRoots {
    pub home: bool,
    pub state: bool,
    pub transfer: bool,
    pub attachments: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const EMPTY_ARCHIVE_ROOTS: ArchiveRoots = ArchiveRoots {
    home: false,
    state: false,
    transfer: false,
    attachments: false,
};

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures archive_root_registration(roles, role, absolute, inode, result)
))]
pub fn register_archive_root(
    mut roles: ArchiveRoots,
    role: &str,
    absolute: bool,
    inode: u64,
) -> Option<ArchiveRoots> {
    if !absolute || inode == 0 {
        return None;
    }
    if role == "home" && !roles.home {
        roles.home = true;
    } else if role == "state" && !roles.state {
        roles.state = true;
    } else if role == "transfer" && !roles.transfer {
        roles.transfer = true;
    } else if role == "attachments" && !roles.attachments {
        roles.attachments = true;
    } else {
        return None;
    }
    Some(roles)
}

// Rule — Register the complete ordered archive role list without dropping a duplicate or invalid row.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures archive_role_list_rule(roots@, result),
))]
pub fn register_archive_roots(roots: &[(&str, bool, u64)]) -> Option<ArchiveRoots> {
    let mut roles = Some(EMPTY_ARCHIVE_ROOTS);
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= roots.len(),
            roles == archive_role_prefix(roots@, index as nat),
        decreases roots.len() - index,
    ))]
    while index < roots.len() {
        if let Some(before) = roles {
            let (role, absolute, inode) = roots[index];
            roles = register_archive_root(before, role, absolute, inode);
        }
        index += 1;
    }
    roles
}

#[cfg_attr(verus_keep_ghost, verus_spec(complete => ensures archive_roots_complete_rule(roles, complete)))]
pub fn archive_roots_complete(roles: ArchiveRoots) -> bool {
    roles.home && roles.state && roles.transfer
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ArchiveRequestFacts<'a> {
    pub format: u32,
    pub nil_operation: bool,
    pub operation: &'a str,
    pub canonical_operation: &'a str,
    pub expected_revision: u64,
    pub epoch: u64,
    pub sandbox: &'a [u8],
    pub home: &'a [u8],
    pub source: &'a [u8],
    pub intent: &'a [u8],
    pub cohort: &'a [u8],
    pub exclusion: &'a [u8],
    pub roots: usize,
    pub absolute_exclusion: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures archive_request_rule(facts, result)))]
pub fn archive_request(facts: ArchiveRequestFacts<'_>) -> Result<(), ()> {
    if facts.format != 1
        || facts.nil_operation
        || facts.operation != facts.canonical_operation
        || facts.expected_revision == 0
        || facts.epoch == 0
        || !archive_identity(facts.sandbox)
        || !archive_identity(facts.home)
        || !lower_hex_64(facts.source)
        || !lower_hex_64(facts.intent)
        || !lower_hex_64(facts.cohort)
        || !lower_hex_64(facts.exclusion)
        || facts.roots < 3
        || facts.roots > 16
        || !facts.absolute_exclusion
    {
        Err(())
    } else {
        Ok(())
    }
}

// The caller supplies UTF-8 bytes from a str. The only non-ASCII Unicode
// control characters are U+0080 through U+009F.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures archive_identity_rule(bytes@, valid)))]
pub fn archive_identity(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.len() > 512 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= bytes.len(), 1 <= bytes.len() <= 512,
            forall |i: int| 0 <= i < index ==> !#[trigger] archive_control_at(bytes@, i),
        decreases bytes.len() - index
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if byte < 32
            || byte == 127
            || byte == 194
                && index + 1 < bytes.len()
                && 128 <= bytes[index + 1]
                && bytes[index + 1] <= 159
        {
            proof! {
                assert(archive_control_at(bytes@, index as int));
                assert(exists |i: int| 0 <= i < bytes.len()
                    && #[trigger] archive_control_at(bytes@, i));
            }
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures archive_request_roots_rule(roles, parent_components@, result)))]
pub fn archive_request_roots(roles: ArchiveRoots, parent_components: &[bool]) -> Result<(), ()> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= parent_components.len(),
            forall |i: int| 0 <= i < index ==> !#[trigger] parent_components@[i],
        decreases parent_components.len() - index,
    ))]
    while index < parent_components.len() {
        if parent_components[index] {
            return Err(());
        }
        index += 1;
    }
    if !archive_roots_complete(roles) {
        Err(())
    } else {
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ExclusionBinding<'a> {
    pub operation: &'a str,
    pub sandbox: &'a str,
    pub source: &'a str,
    pub cohort: &'a str,
    pub home: &'a str,
    pub intent: &'a str,
    pub epoch: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ExclusionEvidence<'a> {
    pub format: u32,
    pub qualified: u64,
    pub expires: u64,
    pub now: u64,
    pub writer_matrix: &'a [u8],
    pub provider_finality: &'a [u8],
    pub physical_fence: &'a [u8],
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires exclusion_names_request(expected, observed, evidence.format) ==> answers_one_result(roots_match),
    ensures exclusion_receipt_rule(expected, observed, evidence, roots_match, result)
))]
pub fn matches_exclusion_receipt<E>(
    expected: ExclusionBinding<'_>,
    observed: ExclusionBinding<'_>,
    evidence: ExclusionEvidence<'_>,
    roots_match: impl FnOnce() -> Result<bool, E>,
) -> Result<bool, E> {
    if evidence.format != 1
        || expected.operation != observed.operation
        || expected.sandbox != observed.sandbox
        || expected.source != observed.source
        || expected.cohort != observed.cohort
        || expected.home != observed.home
    {
        return Ok(false);
    }
    Ok(roots_match()?
        && expected.intent == observed.intent
        && expected.epoch == observed.epoch
        && exclusion_window(evidence.qualified, evidence.expires, evidence.now)
        && lower_hex_64(evidence.writer_matrix)
        && lower_hex_64(evidence.provider_finality)
        && lower_hex_64(evidence.physical_fence))
}

#[cfg_attr(verus_keep_ghost, verus_spec(current => ensures failed_epoch_rule(active, failed, current)))]
pub fn failed_epoch_is_current(active: Option<u64>, failed: u64) -> bool {
    match active {
        Some(active) => active == failed,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures archive_without_gate_rule(markers@, result)))]
pub fn archive_without_gate(markers: &[bool]) -> Option<bool> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= markers.len(),
            forall |i: int| 0 <= i < index ==> !#[trigger] markers@[i],
        decreases markers.len() - index,
    ))]
    while index < markers.len() {
        if markers[index] {
            return None;
        }
        index += 1;
    }
    Some(false)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReceiptFields<'a> {
    pub manifest: &'a str,
    pub custody: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    requires same_receipt_fields(expected, observed) ==> answers_one_result(read_verification),
    ensures archive_receipt_rule(expected, observed, read_verification, accepted)
))]
pub fn archive_receipt_matches(
    expected: ReceiptFields<'_>,
    observed: ReceiptFields<'_>,
    read_verification: impl FnOnce() -> bool,
) -> bool {
    expected.manifest == observed.manifest
        && expected.custody == observed.custody
        && read_verification()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ArchiveObjectIdentity<'a> {
    pub key: &'a str,
    pub generation: &'a str,
    pub digest: &'a str,
    pub bytes: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ArchiveVerification<'a> {
    pub format: u32,
    pub payload_digest: &'a str,
    pub operation: &'a str,
    pub manifest: ArchiveObjectIdentity<'a>,
    pub custody_digest: &'a [u8],
    pub restore_digest: &'a [u8],
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures archive_verification_rule(operation, manifest, payload_digest, observed, accepted)
))]
pub fn matches_archive_verification(
    operation: &str,
    manifest: ArchiveObjectIdentity<'_>,
    payload_digest: &str,
    observed: ArchiveVerification<'_>,
) -> bool {
    observed.payload_digest == payload_digest
        && observed.format == 1
        && observed.operation == operation
        && observed.manifest.key == manifest.key
        && observed.manifest.generation == manifest.generation
        && observed.manifest.digest == manifest.digest
        && observed.manifest.bytes == manifest.bytes
        && lower_hex_64(observed.custody_digest)
        && lower_hex_64(observed.restore_digest)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires source.is_ok() ==> answers_one_result(receipt),
    ensures archive_release_rule(source, receipt, result)
))]
pub fn finish_archive<E>(
    source: Result<(), E>,
    receipt: impl FnOnce() -> Result<(), E>,
) -> Result<bool, E> {
    source?;
    receipt()?;
    Ok(false)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CleanupGate {
    Refused,
    CheckLegacyMutation,
    Proceed,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_gate_rule(executing, admission_closed, has_command_claim, result)))]
pub fn cleanup_gate(
    executing: bool,
    admission_closed: bool,
    has_command_claim: bool,
) -> CleanupGate {
    if executing {
        CleanupGate::Refused
    } else if !admission_closed || has_command_claim {
        CleanupGate::Proceed
    } else {
        CleanupGate::CheckLegacyMutation
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_check_rule(executing, admission_closed, has_command_claim, result)))]
pub fn cleanup_check_required(
    executing: bool,
    admission_closed: bool,
    has_command_claim: bool,
) -> Result<bool, ()> {
    match cleanup_gate(executing, admission_closed, has_command_claim) {
        CleanupGate::Refused => Err(()),
        CleanupGate::CheckLegacyMutation => Ok(true),
        CleanupGate::Proceed => Ok(false),
    }
}

/// The identity of a pending operation changes only on a different sequence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures new_operation_rule(previous, next, result)))]
pub fn is_new_operation(previous: Option<u64>, next: u64) -> bool {
    match previous {
        None => true,
        Some(old) => old != next,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures queued_input_already_admitted(previous@, next@, result)))]
pub fn retains_queued_inputs(previous: &[u64], next: &[u64]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= next.len(),
                  forall |i: int| 0 <= i < index ==> queued_sequence(previous@, next@[i]),
        decreases next.len() - index
    ))]
    while index < next.len() {
        if !contains_sequence(previous, next[index]) {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures queue_membership_rule(previous@, sequence, result)))]
pub fn contains_sequence(previous: &[u64], sequence: u64) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= previous.len(),
                  forall |i: int| 0 <= i < index ==> previous@[i] != sequence,
        decreases previous.len() - index
    ))]
    while index < previous.len() {
        if previous[index] == sequence {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct NewOperation {
    pub sends_message: bool,
    pub turn_sequence: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ObservedOperation {
    pub sequence: u64,
    pub operation: NewOperation,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum CleanupLog {
    Other,
    TurnStarted,
    OwnerMessage,
}

// Rule — Find turn starts and owner messages anywhere in the retained mutation log.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures cleanup_log_presence(logs@, out)))]
pub fn classify_cleanup_logs(logs: &[CleanupLog]) -> (bool, bool) {
    let mut turn_started = false;
    let mut owner_message = false;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= logs.len(),
            turn_started == (exists |i: int| 0 <= i < index && #[trigger] logs@[i] is TurnStarted),
            owner_message == (exists |i: int| 0 <= i < index && #[trigger] logs@[i] is OwnerMessage),
        decreases logs.len() - index,
    ))]
    while index < logs.len() {
        match logs[index] {
            CleanupLog::TurnStarted => turn_started = true,
            CleanupLog::OwnerMessage => owner_message = true,
            CleanupLog::Other => (),
        }
        index += 1;
    }
    (turn_started, owner_message)
}

// Rule — A new cleanup obligation has no exact match among the entire previous list.
#[cfg_attr(verus_keep_ghost, verus_spec(added => ensures cleanup_obligation_added(previous@, next@, added)))]
pub fn adds_cleanup_obligation(previous: &[(u8, &str, &str)], next: &[(u8, &str, &str)]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= next.len(),
            forall |i: int| 0 <= i < index ==> retained_cleanup_obligation(previous@, #[trigger] next@[i]),
        decreases next.len() - index,
    ))]
    while index < next.len() {
        let debt = next[index];
        let retained = previous.iter().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(equal: bool => ensures equal == same_cleanup_obligation(*prior, debt)))]
            |prior| prior.0 == debt.0 && prior.1 == debt.1 && prior.2 == debt.2,
        );
        if !retained {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!retained_cleanup_obligation(previous@, next@[index as int]));
            }
            return true;
        }
        index += 1;
    }
    false
}

// Rule — An empty effect journal has no supplied witness marker and every required array exists with zero items.
#[cfg_attr(verus_keep_ghost, verus_spec(empty => ensures empty_effect_journal_evidence(markers@, arrays@, empty)))]
pub fn effect_journal_is_empty(markers: &[bool], arrays: &[Option<usize>]) -> bool {
    let mut marker = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant marker <= markers.len(),
            forall |i: int| 0 <= i < marker ==> !#[trigger] markers@[i],
        decreases markers.len() - marker,
    ))]
    while marker < markers.len() {
        if markers[marker] {
            return false;
        }
        marker += 1;
    }
    let mut array = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant array <= arrays.len(),
            forall |i: int| 0 <= i < markers.len() ==> !#[trigger] markers@[i],
            forall |i: int| 0 <= i < array ==> #[trigger] arrays@[i] == Some(0usize),
        decreases arrays.len() - array,
    ))]
    while array < arrays.len() {
        if arrays[array] != Some(0) {
            return false;
        }
        array += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum StartupOrigin {
    Manual,
    Lifecycle,
    WorkspaceProfile,
    Trigger,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ManualStartupEvidence<'a> {
    pub origin: StartupOrigin,
    pub agent_status: AgentStatus,
    pub workspace_status: WorkspaceStatus,
    pub worktree_status: WorktreeStatus,
    pub agent: &'a str,
    pub worktree_agent: Option<&'a str>,
    pub receipt_count: usize,
    pub cleanup_debt_count: usize,
    pub resolved_skills: bool,
    pub warm_conversation: bool,
    pub live_skill_count: usize,
    pub conversation: bool,
    pub runtime_generation: bool,
    pub active_turn: bool,
    pub operation: bool,
    pub queued_messages: usize,
    pub ready: bool,
    pub startup_markers: [bool; 3],
    pub retained_markers: [bool; 10],
    pub work_arrays: [Option<usize>; 2],
}

// Rule — Require the exact unopened manual startup and every empty journal observation before receipt-free deletion.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures manual_startup_delete_rule(evidence, stored, expected, allowed),
))]
pub fn manual_startup_delete_allowed(
    evidence: &ManualStartupEvidence<'_>,
    stored: Option<&ActiveOpLease>,
    expected: Option<&ActiveOpLease>,
) -> bool {
    if !matches!(evidence.origin, StartupOrigin::Manual)
        || !matches!(evidence.agent_status, AgentStatus::Starting)
        || !matches!(evidence.workspace_status, WorkspaceStatus::Removing)
        || !matches!(evidence.worktree_status, WorktreeStatus::Creating)
    {
        return false;
    }
    let Some(worktree_agent) = evidence.worktree_agent else {
        return false;
    };
    let (Some(stored), Some(expected)) = (stored, expected) else {
        return false;
    };
    let stored_until_ms = stored.observe().until_ms;
    if worktree_agent != evidence.agent
        || stored_until_ms <= 0
        || stored_until_ms != expected.observe().until_ms
        || !stored.renews(expected)
    {
        return false;
    }
    evidence.receipt_count == 0
        && evidence.cleanup_debt_count == 0
        && !evidence.resolved_skills
        && !evidence.warm_conversation
        && evidence.live_skill_count == 0
        && !evidence.conversation
        && !evidence.runtime_generation
        && !evidence.active_turn
        && !evidence.operation
        && evidence.queued_messages == 0
        && !evidence.ready
        && effect_journal_is_empty(&evidence.startup_markers, &[])
        && effect_journal_is_empty(&evidence.retained_markers, &evidence.work_arrays)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct LegacyCleanupMutation<'a> {
    pub prior_operation: Option<u64>,
    pub next_operation: Option<ObservedOperation>,
    pub active_turn: Option<u64>,
    pub previous_queue: &'a [u64],
    pub next_queue: &'a [u64],
    pub prior_first_message: bool,
    pub next_first_message: bool,
    pub logs: &'a [CleanupLog],
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_cleanup_result_rule(mutation, result)))]
pub fn legacy_cleanup_result(mutation: LegacyCleanupMutation<'_>) -> Result<(), ()> {
    let new_operation = match mutation.next_operation {
        Some(next) if is_new_operation(mutation.prior_operation, next.sequence) => {
            Some(next.operation)
        }
        _ => None,
    };
    let keeps_queue = retains_queued_inputs(mutation.previous_queue, mutation.next_queue);
    let adds_first_message = !mutation.prior_first_message && mutation.next_first_message;
    let (logs_turn_start, logs_owner_message) = classify_cleanup_logs(mutation.logs);
    if cleanup_allows_legacy(
        new_operation,
        mutation.active_turn,
        keeps_queue,
        adds_first_message,
        logs_turn_start,
        logs_owner_message,
    ) {
        Ok(())
    } else {
        Err(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_cleanup_compatible(operation, active_turn, keeps_queue, adds_first_message, logs_turn_start, logs_owner_message, result)))]
pub fn cleanup_allows_legacy(
    operation: Option<NewOperation>,
    active_turn: Option<u64>,
    keeps_queue: bool,
    adds_first_message: bool,
    logs_turn_start: bool,
    logs_owner_message: bool,
) -> bool {
    if !keeps_queue || adds_first_message || logs_turn_start {
        return false;
    }
    match operation {
        Some(NewOperation {
            sends_message: true,
            ..
        }) => false,
        Some(NewOperation { turn_sequence, .. }) => {
            !logs_owner_message || active_turn == Some(turn_sequence)
        }
        None => !logs_owner_message,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures marker_presence_rule(markers@, result)))]
pub fn retains_channel_storage(markers: &[bool]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= markers.len(),
                  forall |i: int| 0 <= i < index ==> !markers@[i],
        decreases markers.len() - index
    ))]
    while index < markers.len() {
        if markers[index] {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(found =>
    ensures census_membership_rule(previous@, name, found)
))]
pub fn namespace_in_census(previous: &[&str], name: &str) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= previous.len(),
            forall |i: int| 0 <= i < index ==> previous@[i]@ != name@,
        decreases previous.len() - index
    ))]
    while index < previous.len() {
        if previous[index] == name {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(compatible =>
    requires !formerly_owned && documents == 0 && bytes == 0 ==> answers_one_result(empty_digest),
    ensures historical_namespace_rule(formerly_owned, documents, bytes, no_objects, empty_digest, compatible)
))]
pub fn historical_namespace_compatible(
    formerly_owned: bool,
    documents: u64,
    bytes: u64,
    no_objects: bool,
    empty_digest: impl FnOnce() -> bool,
) -> bool {
    formerly_owned || documents == 0 && bytes == 0 && empty_digest() && no_objects
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures finalization_presence_rule(has_receipt, has_history_seal, result)))]
pub fn finalization_presence(has_receipt: bool, has_history_seal: bool) -> Result<bool, ()> {
    if !has_receipt && has_history_seal {
        Err(())
    } else {
        Ok(has_receipt)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct FinalizationIdentity<'a> {
    pub allocation: &'a str,
    pub sandbox: &'a str,
    pub created_at: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures finalization_identity_rule(schema, expected, sealed, result)))]
pub fn finalization_identity(
    schema: u16,
    expected: FinalizationIdentity<'_>,
    sealed: FinalizationIdentity<'_>,
) -> Result<(), ()> {
    if schema == 1
        && expected.allocation == sealed.allocation
        && expected.sandbox == sealed.sandbox
        && expected.created_at == sealed.created_at
    {
        Ok(())
    } else {
        Err(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_text_rule(stored, computed, result)))]
pub fn retained_text(stored: Option<&str>, computed: &str) -> Result<(), ()> {
    match stored {
        Some(value) if value == computed => Ok(()),
        _ => Err(()),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RetiredFinalization<'a> {
    pub status: Option<&'a str>,
    pub retired_at: Option<&'a str>,
    pub sealed_at: &'a str,
    pub receipt_at: &'a str,
    pub purge_pending: bool,
    pub has_runtime: bool,
    pub has_home: bool,
    pub work_step: Option<&'a str>,
    pub has_work_lease: bool,
    pub has_credential: bool,
    pub has_pending_credential: bool,
    pub has_revoke_debt: bool,
    pub provider_finality: &'a [u8],
    pub retirement_state: &'a [u8],
    pub storage_audit: &'a [u8],
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures finalization_retired_rule(facts, result)))]
pub fn finalization_retired(facts: RetiredFinalization<'_>) -> Result<(), ()> {
    retained_text(facts.status, "retired")?;
    retained_text(facts.retired_at, facts.receipt_at)?;
    retained_text(Some(facts.sealed_at), facts.receipt_at)?;
    if facts.purge_pending || facts.has_runtime || facts.has_home {
        return Err(());
    }
    retained_text(facts.work_step, "none")?;
    if facts.has_work_lease
        || facts.has_credential
        || facts.has_pending_credential
        || facts.has_revoke_debt
    {
        return Err(());
    }
    if lower_hex_64(facts.provider_finality)
        && lower_hex_64(facts.retirement_state)
        && lower_hex_64(facts.storage_audit)
    {
        Ok(())
    } else {
        Err(())
    }
}
