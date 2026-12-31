use cma_core_store::agent_worker_transaction::adoption_witness::rules::State;
use cma_core_store::agent_worker_transaction::pending_adoption::retirement::rules::*;
use cma_kit_mongo::transactions::CommitResolution;
use vstd::prelude::*;

verus! {

fn only_an_expired_admission_is_retired() {
    let due = retirement_due(State::Admitted, true, false);
    let early = retirement_due(State::Admitted, false, false);
    let live = retirement_due(State::Admitted, true, true);
    let published = retirement_due(State::Published, true, false);
    let retired = retirement_due(State::Retired, true, false);
    assert(due && !early && !live && !published && !retired); // checks adoption_expiry_rule with adoption_retirement_client::only_an_expired_admission_is_retired in adoption_retirement::only_an_expired_admission_is_retired
}

fn a_changed_source_is_never_retired() {
    let kept = retained_source(true, Some(false), Some(true));
    let other = retained_source(false, None, None);
    let segmented = retained_source(true, Some(true), None);
    let changed = retained_source(true, Some(false), Some(false));
    let format = retained_source(true, None, Some(true));
    let source = retained_source(true, Some(false), None);
    assert(kept is Unchanged && other is Changed && segmented is Changed && changed is Changed && format is FormatUnreadable && source is SourceUnreadable); // checks adoption_retained_rule with adoption_retirement_client::a_changed_source_is_never_retired in adoption_retirement::a_changed_source_is_never_retired
}

fn a_receipt_refuses_the_retirement() {
    let none = unpublished::<u64>(None);
    let stored = unpublished(Some(7u64));
    assert(none && !stored); // checks adoption_receipt_rule with adoption_retirement_client::a_receipt_refuses_the_retirement in adoption_retirement::a_receipt_ends_the_retirement
}

fn every_position_fits_its_stored_number() {
    let kept = retired_position(1, 2, Some(3));
    let last = retired_position(0x7fff_ffff_ffff_ffff, 2, Some(3));
    let revision = retired_position(0x8000_0000_0000_0000, 2, Some(3));
    let sequence = retired_position(1, 0x8000_0000_0000_0000, Some(3));
    let fence = retired_position(1, 2, Some(0x8000_0000_0000_0000));
    let none = retired_position(1, 2, None);
    assert(kept == Some((1i64, 2i64, 3i64)) && last == Some((i64::MAX, 2i64, 3i64)) && revision is None && sequence is None && fence is None && none is None); // checks adoption_position_rule with adoption_retirement_client::every_position_fits_its_stored_number in adoption_retirement::every_position_fits_its_stored_number
}

fn only_a_written_retirement_is_committed() {
    let written = retirement_written(Some(true));
    let refused = retirement_written(Some(false));
    let failed = retirement_written(None);
    assert(written && !refused && !failed); // checks adoption_settlement_rule with adoption_retirement_client::only_a_written_retirement_is_committed in adoption_retirement::an_unwritten_retirement_is_aborted
}

fn only_a_commit_proves_the_retirement() {
    let committed = retired_by::<u64>(CommitResolution::Committed);
    let retry = retired_by(CommitResolution::Retry(7u64));
    let unknown = retired_by(CommitResolution::Unknown(7u64));
    let failed = retired_by(CommitResolution::Failed(7u64));
    assert(committed == Some(true) && retry == Some(false) && unknown is None && failed is None); // checks adoption_commit_rule with adoption_retirement_client::only_a_commit_proves_the_retirement in adoption_retirement::only_a_commit_proves_the_retirement
}

}
