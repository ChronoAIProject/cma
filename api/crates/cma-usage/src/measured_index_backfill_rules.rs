//! Decide when an indexed generation can resume, certify, or hand off.

use crate::{
    completeness_contract::digest,
    measured_index_generation_rules::IndexedGenerationEvidence,
    measured_index_writer_rules::measured_index_write_increment,
    usage_outbox_rules::same_outbox_text,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_index_backfill_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum IndexedBackfillCommit {
    Committed,
    Retry,
    Unknown,
    Failed,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    measured_index_backfill_committed_rule(disposition, value, result)
))]
pub fn measured_index_backfill_committed<T>(
    disposition: IndexedBackfillCommit,
    value: T,
) -> Option<T> {
    match disposition {
        IndexedBackfillCommit::Committed => Some(value),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum IndexedRetainedCertificate<T> {
    Build(Option<T>),
    Retain(T),
    Corrupt,
}

#[cfg_attr(verus_keep_ghost, verus_spec(decision => ensures
    measured_index_retained_certificate_rule(ready, retained, decision)
))]
pub fn measured_index_retained_certificate<T>(
    ready: bool,
    retained: Option<T>,
) -> IndexedRetainedCertificate<T> {
    match (ready, retained) {
        (true, Some(certificate)) => IndexedRetainedCertificate::Retain(certificate),
        (true, None) => IndexedRetainedCertificate::Corrupt,
        (false, retained) => IndexedRetainedCertificate::Build(retained),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(generation => ensures
    measured_index_backfill_epoch_rule(predecessor, generation)
))]
pub fn measured_index_backfill_epoch(predecessor: Option<u64>) -> Option<u64> {
    match predecessor {
        Some(previous) => measured_index_write_increment(previous),
        None => Some(1),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(previous => ensures
    measured_index_previous_epoch_rule(generation, previous)
))]
pub fn measured_index_previous_epoch(generation: u64) -> Option<u64> {
    generation.checked_sub(1)
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    measured_index_backfill_predecessor_input_rule(expected, valid)
))]
pub fn measured_index_backfill_predecessor_input(expected: Option<&str>) -> bool {
    match expected {
        Some(expected) => digest(expected),
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexedBackfillCursor<'a> {
    Start,
    After(&'a str),
}

#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures
    measured_index_backfill_cursor_rule(retained, read)
))]
pub fn measured_index_backfill_cursor(retained: Option<&str>) -> IndexedBackfillCursor<'_> {
    match retained {
        Some(key) => IndexedBackfillCursor::After(key),
        None => IndexedBackfillCursor::Start,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexedBackfillPage {
    Done(u64),
    ReadOriginals,
    WritePage,
}

#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures
    measured_index_backfill_page_rule(rows, ready, fetched, step)
))]
pub fn measured_index_backfill_page(
    rows: u64,
    ready: bool,
    fetched: Option<usize>,
) -> IndexedBackfillPage {
    if ready || fetched == Some(0) {
        IndexedBackfillPage::Done(rows)
    } else if fetched.is_none() {
        IndexedBackfillPage::ReadOriginals
    } else {
        IndexedBackfillPage::WritePage
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures
    measured_index_certified_count_rule(trailing_projection, observed, retained, accepted)
))]
pub fn measured_index_certified_count(trailing_projection: bool, observed: u64, retained: u64) -> bool {
    !trailing_projection && observed == retained
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    requires
        !trailing_projection && observed == retained ==> measured_index_single_answer_ready(projection_digest),
    ensures measured_index_certified_stream_rule(
        trailing_projection, observed, retained, original_digest, projection_digest, accepted,
    )
))]
pub fn measured_index_certified_stream<Digest: FnOnce() -> String>(
    trailing_projection: bool,
    observed: u64,
    retained: u64,
    original_digest: &str,
    projection_digest: Digest,
) -> bool {
    if !measured_index_certified_count(trailing_projection, observed, retained) {
        return false;
    }
    let projected = projection_digest();
    same_outbox_text(Some(original_digest), Some(projected.as_str()))
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures
    measured_index_certified_predecessor_rule(
        generation, observed, previous_generation, previous_rows, previous_ready,
        writer_floor, previous_floor, accepted,
    )
))]
pub fn measured_index_certified_predecessor(
    generation: u64,
    observed: u64,
    previous_generation: u64,
    previous_rows: u64,
    previous_ready: bool,
    writer_floor: &str,
    previous_floor: &str,
) -> bool {
    previous_ready
        && previous_rows == observed
        && measured_index_previous_epoch(generation) == Some(previous_generation)
        && same_outbox_text(Some(writer_floor), Some(previous_floor))
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    requires permit.is_some() ==> measured_index_single_answer_ready(compare),
    ensures measured_index_certify_permitted_projection_rule(permit, compare, accepted)
))]
pub fn measured_index_certify_permitted_projection<Compare: FnOnce() -> bool>(
    permit: Option<u8>,
    compare: Compare,
) -> bool {
    permit.is_some() && compare()
}

#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures
    measured_index_same_certification_header_rule(left, right, same)
))]
pub fn measured_index_same_certification_header(
    left: &IndexedGenerationEvidence<'_>,
    right: &IndexedGenerationEvidence<'_>,
) -> bool {
    left.generation == right.generation
        && left.revision == right.revision
        && left.ready == right.ready
        && left.backfilled == right.backfilled
        && same_outbox_text(Some(left.writer_floor), Some(right.writer_floor))
        && same_outbox_text(left.predecessor, right.predecessor)
        && same_outbox_text(left.cursor, right.cursor)
        && match (&left.certification, &right.certification) {
            (None, None) => true,
            (Some(a), Some(b)) => {
                a.rows == b.rows && same_outbox_text(Some(a.digest), Some(b.digest))
            }
            _ => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    requires measured_index_same_certification_header_rule(left, right, true)
        ==> measured_index_single_answer_ready(directory),
    ensures measured_index_same_certification_root_rule(left, right, directory, same)
))]
pub fn measured_index_same_certification_root<Directory: FnOnce() -> bool>(
    left: &IndexedGenerationEvidence<'_>,
    right: &IndexedGenerationEvidence<'_>,
    directory: Directory,
) -> bool {
    measured_index_same_certification_header(left, right) && directory()
}

#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures
    measured_index_same_certification_directory_rule(left, right, same)
))]
pub fn measured_index_same_certification_directory(
    left: &[(&str, &str)],
    right: &[(&str, &str)],
) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= left.len(), left.len() == right.len(),
            forall |i: int| 0 <= i < index ==>
                measured_index_same_directory_entry(#[trigger] left@[i], right@[i]),
        decreases left.len() - index,
    ))]
    while index < left.len() {
        let (left_key, left_digest) = left[index];
        let (right_key, right_digest) = right[index];
        if !same_outbox_text(Some(left_key), Some(right_key))
            || !same_outbox_text(Some(left_digest), Some(right_digest))
        {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures
    measured_index_same_certification_scope_rule(observed, retained, same)
))]
pub fn measured_index_same_certification_scope(
    observed: &[(&str, &str)],
    retained: &[(&str, &str)],
) -> bool {
    !observed.is_empty() && measured_index_same_certification_directory(observed, retained)
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures
    measured_index_nonempty_directory_rule(rows, maximum, allowed)
))]
pub fn measured_index_nonempty_directory(rows: usize, maximum: usize) -> bool {
    rows > 0 && rows <= maximum
}

#[cfg_attr(verus_keep_ghost, verus_spec(total => ensures
    measured_index_backfill_row_total_rule(counts, total)
))]
pub fn measured_index_backfill_row_total(counts: &[u64]) -> Option<u64> {
    let mut index = 0;
    let mut total = 0u64;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= counts.len(),
            total as int == measured_index_prefix_rows(counts@.take(index as int)),
            forall |n: int| 0 <= n <= index ==> #[trigger] measured_index_prefix_rows(counts@.take(n)) <= u64::MAX,
        decreases counts.len() - index,
    ))]
    while index < counts.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let prefix = counts@.take(index as int + 1);
            assert(prefix.drop_last() =~= counts@.take(index as int));
            assert(prefix.last() == counts@[index as int]);
            reveal_with_fuel(measured_index_prefix_rows, 1);
            assert(measured_index_prefix_rows(prefix) == total as int + counts@[index as int] as int);
        }
        total = match total.checked_add(counts[index]) {
            Some(sum) => sum,
            None => {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(exists |n: int| 0 <= n <= counts.len()
                        && #[trigger] measured_index_prefix_rows(counts@.take(n)) > u64::MAX)
                        by {
                            let n = index as int + 1;
                            assert(0 <= n <= counts.len());
                            assert(measured_index_prefix_rows(counts@.take(n)) > u64::MAX);
                        };
                }
                return None;
            }
        };
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(counts@.take(index as int) =~= counts@);
    }
    Some(total)
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures
    measured_index_certified_shard_rows_rule(backfilled, observed, shards, accepted)
))]
pub fn measured_index_certified_shard_rows(
    backfilled: u64,
    observed: u64,
    shards: &[(u64, Option<u64>)],
) -> bool {
    if backfilled != observed {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= shards.len(), backfilled == observed,
            forall |i: int| 0 <= i < index ==> measured_index_shard_row_count(#[trigger] shards@[i]),
        decreases shards.len() - index,
    ))]
    while index < shards.len() {
        let (retained, actual) = shards[index];
        let actual = match actual {
            Some(count) => count,
            None => 0,
        };
        if retained != actual {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexedBackfillCreation {
    Shard(u8),
    Calendar,
    PublishFirst,
    Handoff,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures
    measured_index_backfill_creation_rule(shards, has_predecessor, plan@)
))]
pub fn measured_index_backfill_creation(
    shards: u8,
    has_predecessor: bool,
) -> Vec<IndexedBackfillCreation> {
    let mut plan = Vec::new();
    let mut shard = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant shard <= shards, plan.len() == shard as int,
            forall |i: int| 0 <= i < shard ==> #[trigger] plan@[i] == IndexedBackfillCreation::Shard(i as u8),
        decreases shards as int - shard as int,
    ))]
    while shard < shards {
        plan.push(IndexedBackfillCreation::Shard(shard));
        shard += 1;
    }
    plan.push(IndexedBackfillCreation::Calendar);
    plan.push(if has_predecessor {
        IndexedBackfillCreation::Handoff
    } else {
        IndexedBackfillCreation::PublishFirst
    });
    plan
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum IndexedPredecessor<'a> {
    Missing,
    Legacy { ready: bool },
    Sharded { retained: Option<&'a str> },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexedHandoff {
    Noop,
    StartFirst,
    CheckLegacy,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures
    measured_index_handoff_rule(expected, root, step)
))]
pub fn measured_index_handoff(expected: Option<&str>, root: IndexedPredecessor<'_>) -> IndexedHandoff {
    match (expected, root) {
        (None, IndexedPredecessor::Missing) => IndexedHandoff::StartFirst,
        (None, _) => IndexedHandoff::Noop,
        (Some(_), IndexedPredecessor::Legacy { ready: true }) => IndexedHandoff::CheckLegacy,
        (Some(digest), IndexedPredecessor::Sharded { retained })
            if same_outbox_text(Some(digest), retained) => IndexedHandoff::Noop,
        _ => IndexedHandoff::Unavailable,
    }
}
