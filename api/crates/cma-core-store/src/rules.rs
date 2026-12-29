#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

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

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures valid == (1 <= limit && limit <= 256)))]
pub fn page_limit(limit: u32) -> bool {
    limit != 0 && limit <= MAX_PAGE_ROWS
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

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures valid == (after as int == before as int + 1)))]
pub fn consecutive(before: i64, after: i64) -> bool {
    before.checked_add(1) == Some(after)
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures valid == (total as int == previous as int + added as int)))]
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

#[cfg_attr(verus_keep_ghost, verus_spec(known => ensures known == (version == Some(1i64) || version == Some(2i64))))]
pub fn known_agent_version(version: Option<i64>) -> bool {
    matches!(version, Some(1 | 2))
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures segment_digest_shape_rule(generic, bytes, valid)))]
pub(crate) fn segment_digest_shape(generic: bool, bytes: usize) -> bool {
    generic && bytes == 32
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures segment_predecessor_rule(ordinal, predecessor, valid)))]
pub(crate) fn segment_predecessor(ordinal: i64, predecessor: Option<bool>) -> bool {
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
    requires adjacent_segments(previous, next) ==> predecessor_matches.requires(()),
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

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures valid == (!settled && match next_at { Some(next) => next <= now, None => true })))]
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

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result as int == if attempt < u32::MAX { attempt as int + 1 } else { u32::MAX as int }))]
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
fn rotated_low_bits(attempt: u32, seed: u64) -> u64 {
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

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures valid == (rows == distinct && distinct == expected && all_expected)))]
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

#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures accepted == (qualified <= now && now < expires && expires as int - qualified as int <= 86_400)
))]
pub fn exclusion_window(qualified: u64, expires: u64, now: u64) -> bool {
    qualified <= now && now < expires && expires - qualified <= 86_400
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub(crate) struct ArchiveRoots {
    pub home: bool,
    pub state: bool,
    pub transfer: bool,
    pub attachments: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) const EMPTY_ARCHIVE_ROOTS: ArchiveRoots = ArchiveRoots {
    home: false,
    state: false,
    transfer: false,
    attachments: false,
};

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures archive_root_registration(roles, role, absolute, inode, result)
))]
pub(crate) fn register_archive_root(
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

#[cfg_attr(verus_keep_ghost, verus_spec(complete => ensures archive_roots_complete_rule(roles, complete)))]
pub(crate) fn archive_roots_complete(roles: ArchiveRoots) -> bool {
    roles.home && roles.state && roles.transfer
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub(crate) struct ExclusionBinding<'a> {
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
pub(crate) struct ExclusionEvidence<'a> {
    pub format: u32,
    pub qualified: u64,
    pub expires: u64,
    pub now: u64,
    pub writer_matrix: &'a [u8],
    pub provider_finality: &'a [u8],
    pub physical_fence: &'a [u8],
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires exclusion_names_request(expected, observed, evidence.format) ==> roots_match.requires(()),
    ensures exclusion_receipt_rule(expected, observed, evidence, roots_match, result)
))]
pub(crate) fn matches_exclusion_receipt<E>(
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

#[cfg_attr(verus_keep_ghost, verus_spec(current => ensures current == (active == Some(failed))))]
pub fn failed_epoch_is_current(active: Option<u64>, failed: u64) -> bool {
    match active {
        Some(active) => active == failed,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures archive_without_gate_rule(has_markers, result)))]
pub fn archive_without_gate(has_markers: bool) -> Option<bool> {
    if has_markers {
        None
    } else {
        Some(false)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReceiptFields<'a> {
    pub manifest: &'a str,
    pub custody: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    requires same_receipt_fields(expected, observed) ==> read_verification.requires(()),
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
pub(crate) struct ArchiveObjectIdentity<'a> {
    pub key: &'a str,
    pub generation: &'a str,
    pub digest: &'a str,
    pub bytes: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub(crate) struct ArchiveVerification<'a> {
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
pub(crate) fn matches_archive_verification(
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
    requires source.is_ok() ==> receipt.requires(()),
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

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == queued_sequence(previous@, sequence)))]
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
    ensures found == census_has_namespace(previous@, name)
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
    requires !formerly_owned && documents == 0 && bytes == 0 ==> empty_digest.requires(()),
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
