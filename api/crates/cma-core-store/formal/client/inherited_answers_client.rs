use cma_core_store::rules::*;
use vstd::prelude::*;

verus! {

/// The same inputs have one answer.
proof fn segment_link_has_one_answer<F: FnOnce() -> bool>(
    previous: SegmentEnd<'_>, next: SegmentStart<'_>, predecessor: F, one: bool, other: bool,
)
    requires
        adjacent_segments(previous, next) ==> answers_one_result(predecessor),
        segment_link_rule(previous, next, predecessor, one),
        segment_link_rule(previous, next, predecessor, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer, an error included.
proof fn matches_exclusion_receipt_has_one_answer<E, F: FnOnce() -> Result<bool, E>>(
    expected: ExclusionBinding<'_>, observed: ExclusionBinding<'_>, evidence: ExclusionEvidence<'_>, roots: F,
    one: Result<bool, E>, other: Result<bool, E>,
)
    requires
        exclusion_names_request(expected, observed, evidence.format) ==> answers_one_result(roots),
        exclusion_receipt_rule(expected, observed, evidence, roots, one),
        exclusion_receipt_rule(expected, observed, evidence, roots, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn archive_receipt_matches_has_one_answer<F: FnOnce() -> bool>(
    expected: ReceiptFields<'_>, observed: ReceiptFields<'_>, read: F, one: bool, other: bool,
)
    requires
        same_receipt_fields(expected, observed) ==> answers_one_result(read),
        archive_receipt_rule(expected, observed, read, one),
        archive_receipt_rule(expected, observed, read, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer, an error included.
proof fn finish_archive_has_one_answer<E, F: FnOnce() -> Result<(), E>>(
    source: Result<(), E>, receipt: F, one: Result<bool, E>, other: Result<bool, E>,
)
    requires
        source.is_ok() ==> answers_one_result(receipt),
        archive_release_rule(source, receipt, one),
        archive_release_rule(source, receipt, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn historical_namespace_compatible_has_one_answer<F: FnOnce() -> bool>(
    owned: bool, documents: u64, bytes: u64, no_objects: bool, empty: F, one: bool, other: bool,
)
    requires
        !owned && documents == 0 && bytes == 0 ==> answers_one_result(empty),
        historical_namespace_rule(owned, documents, bytes, no_objects, empty, one),
        historical_namespace_rule(owned, documents, bytes, no_objects, empty, other),
    ensures
        one == other,
{
}

}
