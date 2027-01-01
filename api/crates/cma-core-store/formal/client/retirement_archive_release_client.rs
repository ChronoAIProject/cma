use cma_core_store::{retirement_archive::release_rules::*, rules::CommitObservation};
use cma_kit_mongo::transactions::CommitResolution;
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;

verus! {

fn check_archive_source_open(digest: &str, other: &str)
    requires digest@ != other@,
{
    let open = archive_source_open((digest, digest), (4, 4), SandboxStatus::Retiring, false);
    let bytes = archive_source_open((other, digest), (4, 4), SandboxStatus::Retiring, false);
    let revision = archive_source_open((digest, digest), (5, 4), SandboxStatus::Retiring, false);
    let retired = archive_source_open((digest, digest), (4, 4), SandboxStatus::Retired, false);
    let gated = archive_source_open((digest, digest), (4, 4), SandboxStatus::Retiring, true);
    assert(open && !bytes && !revision && !retired && !gated); // checks archive_source_open_rule with check_archive_source_open in retirement_archive_release::only_the_exact_retiring_row_is_a_source
}

fn check_archive_evidence_next() {
    let kept = archive_evidence_next(Some(true), true);
    let other = archive_evidence_next(Some(false), false);
    let first = archive_evidence_next(None, false);
    let second = archive_evidence_next(None, true);
    assert(kept is Kept && other is Refuse && first is Write && second is Refuse); // checks archive_evidence_next_rule with check_archive_evidence_next in retirement_archive_release::evidence_is_written_at_most_once
}

fn check_archive_release_next() {
    let replay = archive_release_next(Some(true), false);
    let proved = archive_release_next(Some(true), true);
    let other = archive_release_next(Some(false), true);
    let release = archive_release_next(None, false);
    assert(replay is Replay && proved is ProveReplay && other is Refuse && release is Release); // checks archive_release_next_rule with check_archive_release_next in retirement_archive_release::a_kept_receipt_is_only_replayed
}

fn check_archive_successor() {
    let next = archive_successor(false, 4);
    let capturing = archive_successor(true, 4);
    let last = archive_successor(false, u64::MAX);
    assert(next == Some(5u64) && capturing is None && last is None); // checks archive_successor_rule with check_archive_successor in retirement_archive_release::an_archive_advances_by_one_revision_outside_a_capture
}

fn check_archive_commit_seen(error: u8) {
    let committed = archive_commit_seen(&CommitResolution::<u8>::Committed, Some(7u32));
    let retry = archive_commit_seen(&CommitResolution::Retry(error), Some(7u32));
    let failed = archive_commit_seen(&CommitResolution::Failed(error), Some(7u32));
    let unknown = archive_commit_seen(&CommitResolution::Unknown(error), Some(7u32));
    assert(committed is Acknowledged && retry is Rejected && failed is Rejected);
    assert(unknown == CommitObservation::Ambiguous(Some(7u32))); // checks archive_commit_seen_rule with check_archive_commit_seen in retirement_archive_release::only_an_unanswered_commit_is_read_again
}

}
