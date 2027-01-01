use cma_core_store::agent_admission::commit::rules::*;
use cma_kit_mongo::transactions::CommitResolution;
use vstd::prelude::*;

verus! {

fn only_a_receipt_is_committed() {
    let receipt = applied_step::<u8, u16, u64>(Applied::Receipt(1u8));
    let refused = applied_step::<u8, u16, u64>(Applied::Refused(2u16));
    let lost = applied_step::<u8, u16, u64>(Applied::AgentDuplicate);
    let unknown = applied_step::<u8, u16, u64>(Applied::Driver { error: 3u64, unknown_commit: true, transient: true });
    let transient = applied_step::<u8, u16, u64>(Applied::Driver { error: 4u64, unknown_commit: false, transient: true });
    let failed = applied_step::<u8, u16, u64>(Applied::Driver { error: 5u64, unknown_commit: false, transient: false });
    assert(receipt == AppliedStep::<u8, u16, u64>::Commit(1u8) && refused == AppliedStep::<u8, u16, u64>::Refuse(2u16) && lost is Replay && unknown is Unanswered && transient == AppliedStep::<u8, u16, u64>::Repeat(4u64) && failed == AppliedStep::<u8, u16, u64>::Fail(5u64)); // checks admission_applied_rule with admission_commit_client::only_a_receipt_is_committed in admission_commit::a_driver_error_is_repeated_only_when_nothing_was_stored
}

fn only_a_known_abort_is_repeated() {
    let committed = commit_step::<u64>(CommitResolution::Committed);
    let retry = commit_step(CommitResolution::Retry(1u64));
    let unknown = commit_step(CommitResolution::Unknown(2u64));
    let failed = commit_step(CommitResolution::Failed(3u64));
    assert(committed is Answer && retry == CommitStep::Repeat(1u64) && unknown == CommitStep::ReadBack(2u64) && failed == CommitStep::Fail(3u64)); // checks admission_commit_rule with admission_commit_client::only_a_known_abort_is_repeated in admission_commit::only_a_known_abort_of_a_commit_is_repeated
}

fn a_missing_value_keeps_its_reason() {
    let present = required::<u8, u16>(Some(7u8), 1u16);
    let missing = required::<u8, u16>(None, 1u16);
    assert(present == Ok::<u8, u16>(7u8) && missing == Err::<u8, u16>(1u16)); // checks admission_required_rule with admission_commit_client::a_missing_value_keeps_its_reason in admission_commit::a_missing_value_is_refused_with_its_reason
}

fn only_a_stored_admission_is_answered() {
    let stored = stored_admission::<u8, u16>(7u8, true, 1u16);
    let unknown = stored_admission::<u8, u16>(7u8, false, 1u16);
    assert(stored == Ok::<u8, u16>(7u8) && unknown == Err::<u8, u16>(1u16)); // checks admission_stored_rule with admission_commit_client::only_a_stored_admission_is_answered in admission_commit::a_missing_value_is_refused_with_its_reason
}

fn a_refused_admission_wakes_nobody() {
    let plain = admission_wakes(true, false);
    let launched = admission_wakes(true, true);
    let refused = admission_wakes(false, true);
    assert(plain.agent && !plain.command && launched.agent && launched.command && !refused.agent && !refused.command); // checks admission_wakes_rule with admission_commit_client::a_refused_admission_wakes_nobody in admission_commit::only_an_admission_that_stands_wakes_its_workers
}

} // verus!
