use crate::{
    completeness_contract::digest_valid,
    measured_index_reader_rules::{measured_index_single_answer, measured_index_single_answer_ready},
    usage_outbox_rules::text_value,
};
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
pub open spec fn measured_index_backfill_committed_rule<T>(
    disposition: IndexedBackfillCommit, value: T, result: Option<T>,
) -> bool {
    &&& (result.is_some() == (disposition is Committed))
    &&& (result matches Some(committed) ==> committed == value)
}

pub open spec fn measured_index_retained_certificate_rule<T>(
    ready: bool, retained: Option<T>, decision: IndexedRetainedCertificate<T>,
) -> bool {
    &&& ((decision is Build) == !ready)
    &&& ((decision is Retain) == (ready && retained.is_some()))
    &&& ((decision is Corrupt) == (ready && retained.is_none()))
    &&& (decision matches IndexedRetainedCertificate::Build(original) ==> original == retained)
    &&& (decision matches IndexedRetainedCertificate::Retain(cert) ==> Some(cert) == retained)
}

pub open spec fn measured_index_backfill_epoch_rule(
    predecessor: Option<u64>, generation: Option<u64>,
) -> bool {
    match predecessor {
        None => generation == Some(1),
        Some(previous) => {
            &&& (generation.is_some() == (previous < u64::MAX))
            &&& (generation matches Some(epoch) ==> epoch as int == previous as int + 1)
        },
    }
}

pub open spec fn measured_index_previous_epoch_rule(generation: u64, previous: Option<u64>) -> bool {
    &&& (previous.is_some() == (generation > 0))
    &&& (previous matches Some(epoch) ==> epoch as int + 1 == generation as int)
}

pub open spec fn measured_index_backfill_predecessor_input_rule(expected: Option<&str>, valid: bool) -> bool {
    valid == (expected.is_none() || (expected matches Some(value) && digest_valid(value@)))
}

pub open spec fn measured_index_backfill_cursor_rule(
    retained: Option<&str>, read: IndexedBackfillCursor<'_>,
) -> bool {
    &&& ((read is Start) == retained.is_none())
    &&& (read matches IndexedBackfillCursor::After(key)
        ==> text_value(Some(key)) == text_value(retained))
}

pub open spec fn measured_index_backfill_page_rule(
    rows: u64, ready: bool, fetched: Option<usize>, step: IndexedBackfillPage,
) -> bool {
    &&& ((step is Done) == (ready || fetched == Some(0)))
    &&& (step matches IndexedBackfillPage::Done(count) ==> count == rows)
    &&& ((step is ReadOriginals) == (!ready && fetched.is_none()))
    &&& ((step is WritePage) == (!ready && fetched.is_some() && fetched.unwrap() > 0))
}

pub open spec fn measured_index_certified_count_rule(
    trailing_projection: bool, observed: u64, retained: u64, accepted: bool,
) -> bool {
    accepted == (!trailing_projection && observed == retained)
}

#[verifier::prophetic]
pub open spec fn measured_index_certified_stream_rule<Digest: FnOnce() -> String>(
    trailing_projection: bool, observed: u64, retained: u64,
    original_digest: &str, projection_digest: Digest, accepted: bool,
) -> bool {
    if trailing_projection || observed != retained {
        !accepted
    } else {
        exists |projected: String| #[trigger] measured_index_single_answer(projection_digest, projected)
            && accepted == (text_value(Some(original_digest)) == Some(projected@))
    }
}

pub open spec fn measured_index_certified_predecessor_rule(
    generation: u64, observed: u64, previous_generation: u64, previous_rows: u64,
    previous_ready: bool, writer_floor: &str, previous_floor: &str, accepted: bool,
) -> bool {
    accepted == (previous_ready
        && previous_rows == observed
        && previous_generation as int + 1 == generation as int
        && text_value(Some(writer_floor)) == text_value(Some(previous_floor)))
}

#[verifier::prophetic]
pub open spec fn measured_index_certify_permitted_projection_rule<Compare: FnOnce() -> bool>(
    permit: Option<u8>, compare: Compare, accepted: bool,
) -> bool {
    &&& (permit.is_none() ==> !accepted)
    &&& (permit.is_some() ==> measured_index_single_answer(compare, accepted))
}

pub open spec fn measured_index_same_certification_header_rule(
    left: &IndexedGenerationEvidence<'_>, right: &IndexedGenerationEvidence<'_>, same: bool,
) -> bool {
    let numerical = left.generation == right.generation
        && left.revision == right.revision && left.backfilled == right.backfilled;
    let recorded = left.ready == right.ready
        && text_value(Some(left.writer_floor)) == text_value(Some(right.writer_floor))
        && text_value(left.predecessor) == text_value(right.predecessor)
        && text_value(left.cursor) == text_value(right.cursor);
    let certificate = match (left.certification, right.certification) {
        (Some(a), Some(b)) => a.rows == b.rows
            && text_value(Some(a.digest)) == text_value(Some(b.digest)),
        (None, None) => true,
        _ => false,
    };
    same == (numerical && recorded && certificate)
}

#[verifier::prophetic]
pub open spec fn measured_index_same_certification_root_rule<Directory: FnOnce() -> bool>(
    left: &IndexedGenerationEvidence<'_>, right: &IndexedGenerationEvidence<'_>,
    directory: Directory, same: bool,
) -> bool {
    &&& (measured_index_same_certification_header_rule(left, right, false) ==> !same)
    &&& (measured_index_same_certification_header_rule(left, right, true) ==> measured_index_single_answer(directory, same))
}

pub open spec fn measured_index_same_directory_entry(
    left: (&str, &str), right: (&str, &str),
) -> bool {
    text_value(Some(left.0)) == text_value(Some(right.0))
        && text_value(Some(left.1)) == text_value(Some(right.1))
}

pub open spec fn measured_index_same_certification_directory_rule(
    left: &[(&str, &str)], right: &[(&str, &str)], same: bool,
) -> bool {
    same == (left.len() == right.len()
        && forall |i: int| 0 <= i < left.len() ==>
            measured_index_same_directory_entry(#[trigger] left@[i], right@[i]))
}

pub open spec fn measured_index_same_certification_scope_rule(
    observed: &[(&str, &str)], retained: &[(&str, &str)], same: bool,
) -> bool {
    same == (observed.len() > 0 && measured_index_same_certification_directory_rule(observed, retained, true))
}

pub open spec fn measured_index_nonempty_directory_rule(
    rows: usize, maximum: usize, allowed: bool,
) -> bool {
    allowed == (1 <= rows <= maximum)
}

pub open spec fn measured_index_prefix_rows(counts: Seq<u64>) -> int
    decreases counts.len()
{
    if counts.len() == 0 {
        0
    } else {
        measured_index_prefix_rows(counts.drop_last()) + counts.last() as int
    }
}

pub open spec fn measured_index_backfill_row_total_rule(counts: &[u64], total: Option<u64>) -> bool {
    let overflow = exists |n: int| 0 <= n <= counts.len()
        && #[trigger] measured_index_prefix_rows(counts@.take(n)) > u64::MAX;
    &&& (total.is_none() == overflow)
    &&& (total matches Some(rows) ==> rows as int == measured_index_prefix_rows(counts@))
}

pub open spec fn measured_index_shard_row_count(shard: (u64, Option<u64>)) -> bool {
    shard.0 == match shard.1 { Some(value) => value, None => 0 }
}

pub open spec fn measured_index_certified_shard_rows_rule(
    backfilled: u64, observed: u64, shards: &[(u64, Option<u64>)], accepted: bool,
) -> bool {
    accepted == (backfilled == observed
        && forall |i: int| 0 <= i < shards.len() ==> measured_index_shard_row_count(#[trigger] shards@[i]))
}

pub open spec fn measured_index_backfill_creation_rule(
    shards: u8, has_predecessor: bool, plan: Seq<IndexedBackfillCreation>,
) -> bool {
    &&& plan.len() == shards as int + 2
    &&& forall |i: int| 0 <= i < shards ==> #[trigger] plan[i] == IndexedBackfillCreation::Shard(i as u8)
    &&& plan[shards as int] is Calendar
    &&& ((plan[shards as int + 1] is Handoff) == has_predecessor)
    &&& ((plan[shards as int + 1] is PublishFirst) == !has_predecessor)
}

pub open spec fn measured_index_handoff_rule(
    expected: Option<&str>, root: IndexedPredecessor<'_>, step: IndexedHandoff,
) -> bool {
    let noop = (expected.is_none() && !(root is Missing))
        || (root matches IndexedPredecessor::Sharded { retained }
            && expected.is_some() && text_value(expected) == text_value(retained));
    let first = expected.is_none() && root is Missing;
    let check = expected.is_some() && root matches IndexedPredecessor::Legacy { ready: true };
    &&& ((step is Noop) == noop)
    &&& ((step is StartFirst) == first)
    &&& ((step is CheckLegacy) == check)
    &&& ((step is Unavailable) == (!noop && !first && !check))
}
}
