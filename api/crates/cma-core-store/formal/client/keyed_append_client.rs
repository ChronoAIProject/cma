use cma_core_store::agent_log_segments::keyed::rules::*;
use cma_core_store::agent_log_storage::publication_admission::rules::AdmissionKind;
use vstd::prelude::*;

verus! {

fn same(left: &u8, right: &u8) -> (same: bool)
    ensures same == (*left == *right),
{
    *left == *right
}

pub fn a_new_attempt_waits_for_the_earlier_one() {
    let clear = attempt_clear::<u8>(None);
    let pending = attempt_clear(Some(&1u8));
    assert(clear && !pending); // checks keyed_attempt_clear_rule with keyed_append_client::a_new_attempt_waits_for_the_earlier_one in agent_log_keyed_append::an_attempt_takes_the_next_fence
}

pub fn a_fence_only_grows() {
    let first = next_fence(StoredFence::Absent);
    let next = next_fence(StoredFence::Int64(7));
    let zero = next_fence(StoredFence::Int64(0));
    let last = next_fence(StoredFence::Int64(i64::MAX));
    let other = next_fence(StoredFence::Other);
    assert(first == Some(1i64) && next == Some(8i64) && zero is None && last is None && other is None); // checks keyed_attempt_fence_rule with keyed_append_client::a_fence_only_grows in agent_log_keyed_append::an_attempt_takes_the_next_fence
}

pub fn a_segmented_log_is_admitted_only_for_a_rollover() {
    let legacy = admission_kind(None);
    let full = admission_kind(Some(true));
    let open = admission_kind(Some(false));
    assert(legacy == Some(AdmissionKind::Activation) && full == Some(AdmissionKind::Rollover) && open is None); // checks keyed_admission_kind_rule with keyed_append_client::a_segmented_log_is_admitted_only_for_a_rollover in agent_log_keyed_append::a_source_names_the_admission_that_it_needs
}

pub fn only_an_activation_checks_the_index() {
    let activation = checks_index(AdmissionKind::Activation);
    let rollover = checks_index(AdmissionKind::Rollover);
    let recovery = checks_index(AdmissionKind::CapacityRecovery);
    assert(activation && !rollover && !recovery); // checks keyed_index_check_rule with keyed_append_client::only_an_activation_checks_the_index in agent_log_keyed_append::only_a_permit_is_staged
}

pub fn only_a_permit_is_staged() {
    let staged = prepared_source(AdmissionKind::Activation, Some(3u8));
    let segmented = prepared_source::<u8>(AdmissionKind::Rollover, None);
    let refused = prepared_source::<u8>(AdmissionKind::Activation, None);
    let recovery = prepared_source::<u8>(AdmissionKind::CapacityRecovery, None);
    assert(staged == PreparedSource::Stage(3u8) && segmented is Segmented && refused is Refused && recovery is Refused); // checks keyed_prepared_source_rule with keyed_append_client::only_a_permit_is_staged in agent_log_keyed_append::only_a_permit_is_staged
}

pub fn only_the_attempted_publication_settles() {
    let settled = settle(Some(&1u8), &1, same);
    let changed = settle(Some(&2u8), &1, same);
    let unresolved = settle(None, &1u8, same);
    assert(settled is Settled && changed is Changed && unresolved is Unresolved); // checks keyed_settlement_rule with keyed_append_client::only_the_attempted_publication_settles in agent_log_keyed_append::only_the_attempted_publication_settles
}

}
