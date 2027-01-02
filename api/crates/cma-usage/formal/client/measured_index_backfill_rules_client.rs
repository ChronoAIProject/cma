use cma_usage::measured_index_backfill_rules::*;
use cma_usage::measured_index_generation_rules::{IndexedCertificate, IndexedGenerationEvidence};
use cma_usage::measured_index_reader_rules::{measured_index_single_answer, measured_index_single_answer_ready};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
pub fn check_backfill_committed<T>(value: T) {
    let committed = measured_index_backfill_committed(IndexedBackfillCommit::Committed, 7u64);
    let retry = measured_index_backfill_committed(IndexedBackfillCommit::Retry, 7u64);
    let unknown = measured_index_backfill_committed(IndexedBackfillCommit::Unknown, 7u64);
    let failed = measured_index_backfill_committed(IndexedBackfillCommit::Failed, 7u64);
    assert(committed == Some(7u64) && retry.is_none() && unknown.is_none() && failed.is_none()); // checks measured_index_backfill_committed_rule as measured_index_backfill_committed with measured_index_backfill_rules::check_backfill_committed in measured_index_boundary::measured_index_backfill_requires_a_confirmed_commit
    let ghost original = value;
    let retained = measured_index_backfill_committed(IndexedBackfillCommit::Committed, value);
    assert(retained == Some(original));
}

pub fn check_retained_certificate() {
    let existing = measured_index_retained_certificate(true, Some(19u64));
    let lost = measured_index_retained_certificate::<u64>(true, None);
    let building = measured_index_retained_certificate(false, Some(17u64));
    assert(existing == IndexedRetainedCertificate::Retain(19) // checks measured_index_retained_certificate_rule as measured_index_retained_certificate with measured_index_backfill_rules::check_retained_certificate in measured_index_boundary::measured_index_backfill_keeps_progress_and_certifies_exactly_one_projection_per_source
        && lost is Corrupt && building == IndexedRetainedCertificate::Build(Some(17)));
}

pub fn check_backfill_epoch() {
    let first = measured_index_backfill_epoch(None);
    let handoff = measured_index_backfill_epoch(Some(7));
    let ceiling = measured_index_backfill_epoch(Some(u64::MAX - 1));
    let overflow = measured_index_backfill_epoch(Some(u64::MAX));
    assert(first == Some(1u64) && handoff == Some(8u64) // checks measured_index_backfill_epoch_rule as measured_index_backfill_epoch with measured_index_backfill_rules::check_backfill_epoch in measured_index_boundary::measured_index_backfill_refuses_a_missing_or_wrong_predecessor
        && ceiling == Some(u64::MAX) && overflow.is_none());
}

pub fn check_previous_epoch() {
    let previous = measured_index_previous_epoch(14);
    let zero = measured_index_previous_epoch(0);
    let first = measured_index_previous_epoch(1);
    assert(previous == Some(13u64) && zero.is_none() && first == Some(0u64)); // checks measured_index_previous_epoch_rule as measured_index_previous_epoch with measured_index_backfill_rules::check_previous_epoch in measured_index_boundary::measured_index_backfill_refuses_a_missing_or_wrong_predecessor
}

pub fn check_predecessor_input(digest: &str)
    requires digest.spec_bytes().len() == 64,
        forall |i: int| 0 <= i < 64 ==> #[trigger] digest.spec_bytes()[i] == b'a',
{
    let blank = measured_index_backfill_predecessor_input(None);
    let valid = measured_index_backfill_predecessor_input(Some(digest));
    let malformed = measured_index_backfill_predecessor_input(Some(""));
    proof {
        reveal_strlit("");
    }
    assert(blank && valid && !malformed); // checks measured_index_backfill_predecessor_input_rule as measured_index_backfill_predecessor_input with measured_index_backfill_rules::check_predecessor_input in measured_index_boundary::measured_index_backfill_refuses_a_missing_or_wrong_predecessor
}

pub fn check_backfill_cursor() {
    let start = measured_index_backfill_cursor(None);
    let next = measured_index_backfill_cursor(Some("retained-key"));
    assert(start is Start && (next matches IndexedBackfillCursor::After(key) && key@ == "retained-key"@)); // checks measured_index_backfill_cursor_rule as measured_index_backfill_cursor with measured_index_backfill_rules::check_backfill_cursor in measured_index_boundary::measured_index_backfill_keeps_progress_and_certifies_exactly_one_projection_per_source
}

pub fn check_backfill_page() {
    let ready = measured_index_backfill_page(13, true, None);
    let empty = measured_index_backfill_page(9, false, Some(0));
    let needs_scan = measured_index_backfill_page(9, false, None);
    let writes = measured_index_backfill_page(9, false, Some(1));
    assert(ready == IndexedBackfillPage::Done(13) && empty == IndexedBackfillPage::Done(9) && needs_scan is ReadOriginals && writes is WritePage); // checks measured_index_backfill_page_rule as measured_index_backfill_page with measured_index_backfill_rules::check_backfill_page in measured_index_boundary::measured_index_backfill_keeps_progress_and_certifies_exactly_one_projection_per_source
}

pub fn check_certified_count() {
    let exact = measured_index_certified_count(false, 3, 3);
    let extra = measured_index_certified_count(true, 3, 3);
    let missing = measured_index_certified_count(false, 2, 3);
    assert(exact && !extra && !missing); // checks measured_index_certified_count_rule as measured_index_certified_count with measured_index_backfill_rules::check_certified_count in measured_index_boundary::measured_index_backfill_keeps_progress_and_certifies_exactly_one_projection_per_source
}

pub fn check_certified_stream(matching: String, other: String, extra_digest: String, missing_digest: String)
    requires matching@ == "original"@, other@ == "different"@,
{
    let ghost original_digest = matching;
    let ghost different_digest = other;
    let match_digest = move || -> (digest: String) ensures digest == original_digest { matching };
    let different = move || -> (digest: String) ensures digest == different_digest { other };
    assert(measured_index_single_answer(match_digest, original_digest));
    assert(measured_index_single_answer(different, different_digest));
    let exact = measured_index_certified_stream(false, 3, 3, "original", match_digest);
    let wrong_digest = measured_index_certified_stream(false, 3, 3, "original", different);
    let extra = measured_index_certified_stream(true, 3, 3, "original",
        move || -> (digest: String) requires false ensures true { extra_digest });
    let missing = measured_index_certified_stream(false, 2, 3, "original",
        move || -> (digest: String) requires false ensures true { missing_digest });
    proof {
        reveal_strlit("original");
        reveal_strlit("different");
    }
    assert(exact && !wrong_digest && !extra && !missing); // checks measured_index_certified_stream_rule as measured_index_certified_stream with measured_index_backfill_rules::check_certified_stream in measured_index_boundary::measured_index_certification_requires_the_exact_stream_and_predecessor
}

proof fn a_certified_stream_has_one_answer<Digest: FnOnce() -> String>(
    trailing: bool, observed: u64, retained: u64, original: &str,
    projected: Digest, one: bool, other: bool,
)
    requires measured_index_certified_stream_rule(trailing, observed, retained, original, projected, one),
        measured_index_certified_stream_rule(trailing, observed, retained, original, projected, other),
    ensures one == other,
{
}

pub fn check_certified_predecessor() {
    let exact = measured_index_certified_predecessor(4, 3, 3, 3, true, "floor", "floor");
    let wrong_floor = measured_index_certified_predecessor(4, 3, 3, 3, true, "floor", "other");
    let building = measured_index_certified_predecessor(4, 3, 3, 3, false, "floor", "floor");
    let wrong_epoch = measured_index_certified_predecessor(4, 3, 2, 3, true, "floor", "floor");
    let wrong_count = measured_index_certified_predecessor(4, 3, 3, 2, true, "floor", "floor");
    let no_previous = measured_index_certified_predecessor(0, 3, u64::MAX, 3, true, "floor", "floor");
    proof {
        reveal_strlit("floor");
        reveal_strlit("other");
    }
    assert(exact && !wrong_floor && !building && !wrong_epoch && !wrong_count && !no_previous); // checks measured_index_certified_predecessor_rule as measured_index_certified_predecessor with measured_index_backfill_rules::check_certified_predecessor in measured_index_boundary::measured_index_certification_requires_the_exact_stream_and_predecessor
}

pub fn check_permitted_projection() {
    let missing = measured_index_certify_permitted_projection(None,
        || -> (matches: bool) requires false ensures matches { true });
    let equal_projection = || -> (matches: bool) ensures matches { true };
    let different_projection = || -> (matches: bool) ensures !matches { false };
    assert(measured_index_single_answer(equal_projection, true));
    assert(measured_index_single_answer(different_projection, false));
    let matches = measured_index_certify_permitted_projection(Some(7), equal_projection);
    let mismatch = measured_index_certify_permitted_projection(Some(7), different_projection);
    assert(!missing && matches && !mismatch); // checks measured_index_certify_permitted_projection_rule as measured_index_certify_permitted_projection with measured_index_backfill_rules::check_permitted_projection in measured_index_boundary::measured_index_certification_requires_the_exact_stream_and_predecessor
}

proof fn a_permitted_projection_has_one_answer<Compare: FnOnce() -> bool>(
    permit: Option<u8>, compare: Compare, one: bool, other: bool,
)
    requires measured_index_certify_permitted_projection_rule(permit, compare, one),
        measured_index_certify_permitted_projection_rule(permit, compare, other),
    ensures one == other,
{
}

pub fn check_certification_header() {
    let current = IndexedGenerationEvidence {
        generation: 2, revision: 7, writer_floor: "floor", predecessor: Some("first"),
        cursor: Some("recent"), backfilled: 3, ready: true,
        certification: Some(IndexedCertificate { rows: 3, digest: "stream" }),
    };
    let stale = IndexedGenerationEvidence {
        generation: 2, revision: 7, writer_floor: "floor", predecessor: Some("first"),
        cursor: Some("earlier"), backfilled: 3, ready: true,
        certification: Some(IndexedCertificate { rows: 3, digest: "stream" }),
    };
    let same = measured_index_same_certification_header(&current, &current);
    let different = measured_index_same_certification_header(&current, &stale);
    proof {
        reveal_strlit("recent");
        reveal_strlit("earlier");
    }
    assert(same && !different); // checks measured_index_same_certification_header_rule as measured_index_same_certification_header with measured_index_backfill_rules::check_certification_header in measured_index_boundary::measured_index_certification_replaces_only_the_exact_checked_root
}

pub fn check_certification_root() {
    let current = IndexedGenerationEvidence {
        generation: 1, revision: 7, writer_floor: "floor", predecessor: None,
        cursor: Some("recent"), backfilled: 3, ready: false, certification: None,
    };
    let stale = IndexedGenerationEvidence {
        generation: 1, revision: 6, writer_floor: "floor", predecessor: None,
        cursor: Some("recent"), backfilled: 3, ready: false, certification: None,
    };
    let equal = || -> (matches: bool) ensures matches { true };
    let different = || -> (matches: bool) ensures !matches { false };
    assert(measured_index_single_answer(equal, true));
    assert(measured_index_single_answer(different, false));
    let unchanged = measured_index_same_certification_root(&current, &current, equal);
    let different_directory = measured_index_same_certification_root(&current, &current, different);
    let different_header = measured_index_same_certification_root(&current, &stale,
        || -> (matches: bool) requires false ensures matches { true });
    assert(unchanged && !different_directory && !different_header); // checks measured_index_same_certification_root_rule as measured_index_same_certification_root with measured_index_backfill_rules::check_certification_root in measured_index_boundary::measured_index_certification_replaces_only_the_exact_checked_root
}

proof fn a_certification_root_has_one_answer<Directory: FnOnce() -> bool>(
    left: &IndexedGenerationEvidence<'_>, right: &IndexedGenerationEvidence<'_>,
    directory: Directory, one: bool, other: bool,
)
    requires measured_index_same_certification_root_rule(left, right, directory, one),
        measured_index_same_certification_root_rule(left, right, directory, other),
    ensures one == other,
{
}

pub fn vague_certification_callbacks_are_refused(first: String, second: String)
    requires first != second,
{
    let ghost original = first;
    let weak_digest = move || -> (output: String) ensures true { first };
    let weak_membership = || -> (matches: bool) ensures true { false };
    assert(weak_digest.ensures((), original) && weak_digest.ensures((), second));
    assert(weak_membership.ensures((), true) && weak_membership.ensures((), false));
    assert(!measured_index_single_answer_ready(weak_digest));
    assert(!measured_index_single_answer_ready(weak_membership));
}

pub fn check_certification_directory() {
    let exact = measured_index_same_certification_directory(&[("10", "first"), ("11", "second")],
        &[("10", "first"), ("11", "second")]);
    let missing = measured_index_same_certification_directory(&[("10", "first"), ("11", "second")],
        &[("10", "first")]);
    let changed = measured_index_same_certification_directory(&[("10", "first"), ("11", "second")],
        &[("10", "first"), ("11", "first")]);
    let wrong_key = measured_index_same_certification_directory(&[("10", "first"), ("11", "second")],
        &[("10", "first"), ("12", "second")]);
    proof {
        reveal_strlit("10");
        reveal_strlit("11");
        reveal_strlit("12");
        reveal_strlit("first");
        reveal_strlit("second");
    }
    assert(exact && !missing && !changed && !wrong_key); // checks measured_index_same_certification_directory_rule as measured_index_same_certification_directory with measured_index_backfill_rules::check_certification_directory in measured_index_boundary::measured_index_certification_replaces_only_the_exact_checked_root
}

pub fn check_certification_scope() {
    let retained = [("owner", ""), ("owner", "series")];
    let equal = measured_index_same_certification_scope(&retained, &retained);
    let empty = measured_index_same_certification_scope(&[], &[]);
    let omitted = measured_index_same_certification_scope(&[("owner", "")], &retained);
    let extra = measured_index_same_certification_scope(&retained,
        &[("owner", ""), ("owner", "series"), ("other", "")]);
    assert(equal && !empty && !omitted && !extra); // checks measured_index_same_certification_scope_rule as measured_index_same_certification_scope with measured_index_backfill_rules::check_certification_scope in measured_index_boundary::measured_index_certification_checks_scope_members_and_shard_totals
}

pub fn check_nonempty_directory() {
    let valid = measured_index_nonempty_directory(1, 24);
    let last = measured_index_nonempty_directory(24, 24);
    let too_many = measured_index_nonempty_directory(25, 24);
    let empty = measured_index_nonempty_directory(0, 24);
    assert(valid && last && !too_many && !empty); // checks measured_index_nonempty_directory_rule as measured_index_nonempty_directory with measured_index_backfill_rules::check_nonempty_directory in measured_index_boundary::measured_index_certification_checks_scope_members_and_shard_totals
}

pub fn check_backfill_row_total() {
    let empty = measured_index_backfill_row_total(&[]);
    let exact = measured_index_backfill_row_total(&[3, 7, 11]);
    let ceiling = measured_index_backfill_row_total(&[u64::MAX - 1, 1]);
    let overflow = measured_index_backfill_row_total(&[u64::MAX, 1]);
    proof {
        reveal_with_fuel(measured_index_prefix_rows, 4);
    }
    assert(empty == Some(0u64) && exact == Some(21u64) // checks measured_index_backfill_row_total_rule as measured_index_backfill_row_total with measured_index_backfill_rules::check_backfill_row_total in measured_index_boundary::measured_index_certification_checks_scope_members_and_shard_totals
        && ceiling == Some(u64::MAX) && overflow.is_none());
}

pub fn check_certified_shard_rows() {
    let exact = measured_index_certified_shard_rows(3, 3, &[(0, None), (3, Some(3))]);
    let swapped = measured_index_certified_shard_rows(3, 3, &[(0, Some(3)), (3, None)]);
    let wrong_total = measured_index_certified_shard_rows(4, 3, &[(0, None), (3, Some(3))]);
    assert(exact && !swapped && !wrong_total); // checks measured_index_certified_shard_rows_rule as measured_index_certified_shard_rows with measured_index_backfill_rules::check_certified_shard_rows in measured_index_boundary::measured_index_certification_checks_scope_members_and_shard_totals
}

pub fn check_backfill_creation() {
    let first = measured_index_backfill_creation(2, false);
    let handoff = measured_index_backfill_creation(64, true);
    assert(first.len() == 4 // checks measured_index_backfill_creation_rule as measured_index_backfill_creation with measured_index_backfill_rules::check_backfill_creation in measured_index_boundary::measured_index_backfill_creates_shards_before_calendar_and_root
        && first[0] == IndexedBackfillCreation::Shard(0)
        && first[1] == IndexedBackfillCreation::Shard(1)
        && first[2] is Calendar && first[3] is PublishFirst
        && handoff.len() == 66 && handoff[63] == IndexedBackfillCreation::Shard(63)
        && handoff[64] is Calendar && handoff[65] is Handoff);
}

pub fn check_handoff() {
    let blank = measured_index_handoff(None, IndexedPredecessor::Missing);
    let absent = measured_index_handoff(Some("retained"), IndexedPredecessor::Missing);
    let live = measured_index_handoff(Some("retained"), IndexedPredecessor::Legacy { ready: true });
    let building = measured_index_handoff(Some("retained"), IndexedPredecessor::Legacy { ready: false });
    let mismatch = measured_index_handoff(Some("retained"), IndexedPredecessor::Sharded { retained: Some("other") });
    let same = measured_index_handoff(Some("retained"), IndexedPredecessor::Sharded { retained: Some("retained") });
    proof {
        reveal_strlit("retained");
        reveal_strlit("other");
    }
    assert(blank is StartFirst && absent is Unavailable && live is CheckLegacy && building is Unavailable && mismatch is Unavailable && same is Noop); // checks measured_index_handoff_rule as measured_index_handoff with measured_index_backfill_rules::check_handoff in measured_index_boundary::measured_index_backfill_refuses_a_missing_or_wrong_predecessor
}
}
