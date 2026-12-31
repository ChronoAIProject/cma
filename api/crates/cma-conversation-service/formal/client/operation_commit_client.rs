use vstd::prelude::*;
use cma_conversation_service::operation_commit::rules::{
    operation_fences, operation_last_sequence, operation_revision, operation_write_retry,
    OperationFences, OperationWrite, Revision,
};

verus! {

pub fn only_write_conflict_can_retry(observed: Result<u32, Option<u64>>) {
    let refused = operation_write_retry::<u32, u64>(Err(Some(47)));
    assert(refused == OperationWrite::Refuse(47)); // checks operation_write_retry_rule with operation_commit_client::only_write_conflict_can_retry in operation_commit::write_retry_keeps_the_original_prepared_operation_or_error
    let prepared = operation_write_retry::<u32, u64>(Ok(29));
    assert(prepared == OperationWrite::Dispatch(29));
    let conflict = operation_write_retry::<u32, u64>(Err(None));
    assert(conflict is Retry);
    let result = operation_write_retry(observed);
    if let OperationWrite::Dispatch(prepared) = result {
        assert(observed == Ok(prepared));
    }
    assert(result is Retry ==> observed == Err(None));
}

pub fn check_operation_revision(current: u64, proposed: u64) {
    let overflow = operation_revision(u64::MAX, u64::MAX);
    assert(overflow == Revision::Overflow); // checks operation_revision_rule with operation_commit_client::check_operation_revision in operation_commit::operation_commit_keeps_exact_admission_fences
    let changed = operation_revision(7, 8);
    assert(changed == Revision::Preserve(8));
    let result = operation_revision(current, proposed);
    assert(result is Advance ==> current == proposed && current < u64::MAX);
    assert(result is Preserve ==> current != proposed);
}

pub fn check_operation_last_sequence(previous: u64, count: usize) {
    let overflow = operation_last_sequence(u64::MAX, 1);
    assert(overflow.is_none()); // checks operation_last_sequence_rule with operation_commit_client::check_operation_last_sequence in operation_commit::operation_commit_keeps_exact_admission_fences
    let advanced = operation_last_sequence(9, 3);
    assert(advanced == Some(12));
    let result = operation_last_sequence(previous, count);
    assert(result is Some ==> result->Some_0 as int == previous as int + count as int);
}

pub fn check_operation_fences(admission: Option<&u64>, observed: OperationFences<u8, u16, u32, u64>) {
    let facts = OperationFences { settings: Some(1u8), command: Some(2u16), execution: Some(3u32), trigger: Some(4u64) };
    let ordinary = operation_fences(None::<&u64>, facts);
    assert(ordinary.settings is None && ordinary.command is None && ordinary.execution is None && ordinary.trigger is None); // checks operation_fences_rule with operation_commit_client::check_operation_fences in operation_commit::operation_commit_keeps_exact_admission_fences
    let guarded = operation_fences(Some(&7u64), facts);
    assert(guarded == facts);
    let result = operation_fences(admission, observed);
    assert(admission is Some ==> result == observed);
    assert(admission is None ==> result.settings is None && result.command is None && result.execution is None && result.trigger is None);
}

}
