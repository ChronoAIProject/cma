use cma_core_store::rules::{
    archive_receipt_answers, archive_receipt_rule, archive_release_answers, archive_release_rule, exclusion_receipt_answers,
    exclusion_receipt_rule, historical_namespace_answers, historical_namespace_rule, segment_link_answers, segment_link_rule,
    ExclusionBinding, ExclusionEvidence, ReceiptFields, SegmentEnd, SegmentStart,
};
use vstd::prelude::*;

verus! {
    /// The same two segments have one answer.
    proof fn segment_link_has_one_answer<F: FnOnce() -> bool>(
        previous: SegmentEnd<'_>, next: SegmentStart<'_>, predecessor: F, one: bool, other: bool,
    )
        requires
            segment_link_answers(previous, next, predecessor),
            segment_link_rule(previous, next, predecessor, one),
            segment_link_rule(previous, next, predecessor, other),
        ensures
            one == other,
    {
    }

    /// The same exclusion receipt has one answer, an error included.
    proof fn matches_exclusion_receipt_has_one_answer<E, F: FnOnce() -> Result<bool, E>>(
        expected: ExclusionBinding<'_>, observed: ExclusionBinding<'_>, evidence: ExclusionEvidence<'_>, roots_match: F,
        one: Result<bool, E>, other: Result<bool, E>,
    )
        requires
            exclusion_receipt_answers(expected, observed, evidence, roots_match),
            exclusion_receipt_rule(expected, observed, evidence, roots_match, one),
            exclusion_receipt_rule(expected, observed, evidence, roots_match, other),
        ensures
            one == other,
    {
    }

    /// The same archive receipt has one answer.
    proof fn archive_receipt_matches_has_one_answer<F: FnOnce() -> bool>(
        expected: ReceiptFields<'_>, observed: ReceiptFields<'_>, read: F, one: bool, other: bool,
    )
        requires
            archive_receipt_answers(expected, observed, read),
            archive_receipt_rule(expected, observed, read, one),
            archive_receipt_rule(expected, observed, read, other),
        ensures
            one == other,
    {
    }

    /// The same release has one answer, an error included.
    proof fn finish_archive_has_one_answer<E, F: FnOnce() -> Result<(), E>>(
        source: Result<(), E>, receipt: F, one: Result<bool, E>, other: Result<bool, E>,
    )
        requires
            archive_release_answers(source, receipt),
            archive_release_rule(source, receipt, one),
            archive_release_rule(source, receipt, other),
        ensures
            one == other,
    {
    }

    /// The same collection has one answer.
    proof fn historical_namespace_compatible_has_one_answer<F: FnOnce() -> bool>(
        formerly_owned: bool, documents: u64, bytes: u64, no_objects: bool, empty_digest: F, one: bool, other: bool,
    )
        requires
            historical_namespace_answers(formerly_owned, documents, bytes, empty_digest),
            historical_namespace_rule(formerly_owned, documents, bytes, no_objects, empty_digest, one),
            historical_namespace_rule(formerly_owned, documents, bytes, no_objects, empty_digest, other),
        ensures
            one == other,
    {
    }
}
