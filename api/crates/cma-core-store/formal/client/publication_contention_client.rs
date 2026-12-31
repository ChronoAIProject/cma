use cma_core_store::agent_worker_transaction::contention::rules::*;
use vstd::prelude::*;

verus! {

fn a_conflict_names_its_own_check() {
    let owner = publication_refusal(true, RefusalSource::OwnerAuthority);
    let lost = publication_refusal(true, RefusalSource::Validation { lease_held: false });
    let held = publication_refusal(true, RefusalSource::Validation { lease_held: true });
    let other_owner = publication_refusal(false, RefusalSource::OwnerAuthority);
    let other_lease = publication_refusal(false, RefusalSource::Validation { lease_held: false });
    assert(owner == Some(PublicationFailure::OwnerAuthorityRefused) && lost == Some(PublicationFailure::WorkLeaseChanged) && held is None && other_owner is None && other_lease is None); // checks publication_refusal_rule with publication_contention_client::a_conflict_names_its_own_check in publication_contention::a_conflict_names_its_own_check
}

fn only_one_code_is_a_write_conflict() {
    let conflict = write_conflict(Some(112));
    let other = write_conflict(Some(111));
    let none = write_conflict(None);
    assert(conflict && !other && !none); // checks write_conflict_rule with publication_contention_client::only_one_code_is_a_write_conflict in publication_contention::only_repeated_or_slow_publications_wait_and_report
}

fn the_first_attempt_starts_at_once() {
    let first = retry_waits(0);
    let second = retry_waits(1);
    assert(!first && second); // checks retry_waits_rule with publication_contention_client::the_first_attempt_starts_at_once in publication_contention::only_repeated_or_slow_publications_wait_and_report
}

fn a_fast_single_attempt_is_not_reported() {
    let fast = publication_reported(99, 1);
    let slow = publication_reported(100, 0);
    let repeated = publication_reported(0, 2);
    assert(!fast && slow && repeated); // checks publication_reported_rule with publication_contention_client::a_fast_single_attempt_is_not_reported in publication_contention::only_repeated_or_slow_publications_wait_and_report
}

fn a_long_time_stays_at_the_largest_number() {
    let short = elapsed_milliseconds(1_500);
    let last = elapsed_milliseconds(0xffff_ffff_ffff_ffff);
    let over = elapsed_milliseconds(0x1_0000_0000_0000_0000);
    assert(short == 1_500 && last == u64::MAX && over == u64::MAX); // checks elapsed_time_rule with publication_contention_client::a_long_time_stays_at_the_largest_number in publication_contention::a_long_time_stays_at_the_largest_number
}

fn each_failure_has_its_own_label() {
    let n0 = failure_label(PublicationFailure::KnownAbortedCas);
    let n1 = failure_label(PublicationFailure::OwnerAuthorityRefused);
    let n2 = failure_label(PublicationFailure::WorkLeaseChanged);
    let n3 = failure_label(PublicationFailure::UnknownCommit);
    assert(n0@ == "known_aborted_cas"@ && n1@ == "owner_authority_refused"@ && n2@ == "work_lease_changed"@ && n3@ == "unknown_commit"@); // checks publication_failure_label_rule with publication_contention_client::each_failure_has_its_own_label in publication_contention::failure_labels_keep_their_names
}

}
