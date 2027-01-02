use cma_operation_runner::fenced_timeout::prepared_store_postimage_rules::{
    prepared_child_fence, prepared_ready_sequence, prepared_startup_receipt,
    prepared_workspace_authority, PreparedStartupSource,
};
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use vstd::prelude::*;

verus! {

pub fn check_prepared_child_fence(lease: u64, accepted: u64, next: u64) {
    let output = prepared_child_fence(lease, accepted, next);
    let raised = prepared_child_fence(18, 22, 5);
    let retained = prepared_child_fence(23, 16, 41);
    let overflow = prepared_child_fence(18, i64::MAX as u64, 0);
    assert((output is Some <==> (lease < i64::MAX as u64 && accepted < i64::MAX as u64)) && (raised matches Some(plan) && plan.receiver == 22 && plan.next == 23) && (retained matches Some(plan) && plan.receiver == 23 && plan.next == 41) && overflow is None); // checks prepared_child_fence_result with prepared_store_postimage_client::check_prepared_child_fence in fenced_timeout::prepared_store_postimage::prepared_children_keep_both_fences_and_ordered_ready_events
}

pub fn check_prepared_ready_sequence(last: u64) {
    let output = prepared_ready_sequence(last);
    let edge = prepared_ready_sequence(u64::MAX - 2);
    let overflow = prepared_ready_sequence(u64::MAX - 1);
    assert((output is Some <==> last as int + 2 <= u64::MAX as int) && (edge matches Some(plan) && plan.opened == u64::MAX - 1 && plan.ready == u64::MAX) && overflow is None); // checks prepared_ready_sequence_result with prepared_store_postimage_client::check_prepared_ready_sequence in fenced_timeout::prepared_store_postimage::prepared_children_keep_both_fences_and_ordered_ready_events
}

pub fn check_prepared_workspace_authority(fence: u64, origin: u64) {
    let output = prepared_workspace_authority("child", "child", MajorOpKind::CreateWorkspace, fence, origin, 17, OpExecPhase::Executing);
    let foreign = prepared_workspace_authority("other", "child", MajorOpKind::CreateWorkspace, 17, 17, 17, OpExecPhase::Executing);
    assert((output <==> (fence == 17 && origin == 17)) && !foreign); // checks prepared_workspace_authority_result with prepared_store_postimage_client::check_prepared_workspace_authority in fenced_timeout::prepared_store_postimage::prepared_workspace_requires_its_original_executing_custody
}

pub fn check_prepared_startup_receipt(pending: bool, receipt: Option<u64>) {
    let rollback = prepared_startup_receipt(PreparedStartupSource::<()>::Rollback, pending, receipt);
    let original = prepared_startup_receipt(PreparedStartupSource::Publication(Some(23u8)), true, Some(41u64));
    let missing_message = prepared_startup_receipt(PreparedStartupSource::Publication(None::<u8>), true, Some(41u64));
    let absent = prepared_startup_receipt(PreparedStartupSource::Publication(None::<u8>), false, None::<u64>);
    assert((rollback is Some <==> (receipt is Some) == pending) && (rollback matches Some(original) ==> original == receipt) && original == Some(Some(41)) && missing_message is None && absent == Some(None)); // checks prepared_startup_receipt_result with prepared_store_postimage_client::check_prepared_startup_receipt in fenced_timeout::prepared_store_postimage::prepared_startup_preserves_the_original_held_receipt
}

}
