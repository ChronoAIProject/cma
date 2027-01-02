use cma_operation_runner::fenced_timeout::provision_pending_recovery_rules::{
    adopted, coverage_start_of, lookup_admits, not_new, provision_pending_lookup,
    provision_window_admission, receipt_ok_spec, AdmissionAction, DIFFERS, LookupAction, NOT_NEW,
    PendingLookup,
    PendingRequest, WindowAdmission, LiveWindow,
};
use vstd::prelude::*;

verus! {

pub fn check_provision_pending_lookup<R, E>(observed: PendingLookup<'_, R, E>) {
    let action = provision_pending_lookup(observed);
    assert(forall|pending: PendingRequest, window: LiveWindow<R>| (action == LookupAction::Admit { pending, window } && lookup_admits(observed, pending, window)) <==> lookup_admits(observed, pending, window)); // checks provision_pending_lookup_result with provision_pending_recovery_client::check_provision_pending_lookup in fenced_timeout::provision_pending_recovery::lookup_branches_on_absence_error_and_the_returned_window
}

pub fn check_provision_window_admission<R>(view: WindowAdmission<'_, R>) {
    let action = provision_window_admission(view);
    assert((!not_new(view) && receipt_ok_spec(view.request, view.receipt, view.current) && (view.current matches Some(prior) && prior.runtime_generation == view.receipt.runtime_generation)) ==> coverage_start_of(view) == view.coverage_start && adopted(view, view.coverage_start, view.receipt)) by {
        reveal(coverage_start_of);
        reveal(adopted);
        reveal(receipt_ok_spec);
    }
    assert(((!not_new(view) && receipt_ok_spec(view.request, view.receipt, view.current) && (view.current matches Some(prior) && prior.runtime_generation == view.receipt.runtime_generation)) ==> action == AdmissionAction::Adopt { coverage_start: view.coverage_start, receipt: view.receipt }) && forall|coverage_start: u64, receipt: LiveWindow<R>| (action == AdmissionAction::Adopt { coverage_start, receipt } && adopted(view, coverage_start, receipt)) <==> adopted(view, coverage_start, receipt)); // checks provision_window_admission_result with provision_pending_recovery_client::check_provision_window_admission in fenced_timeout::provision_pending_recovery::admission_checks_the_retained_window_before_the_receipt
}

pub fn check_absence_settles() {
    let action = provision_pending_lookup::<u8, u8>(PendingLookup::NoPending);
    assert(action == LookupAction::Settled);
}

pub fn check_absent_receipt_reserves_the_same_request(pending: PendingRequest) {
    let action = provision_pending_lookup::<u8, u8>(PendingLookup::Recovered { pending, found: Ok(None) });
    assert(action == LookupAction::Reserve(pending)); // checks provision_pending_lookup_result as provision_pending_replay_result with provision_pending_recovery_client::check_absent_receipt_reserves_the_same_request in fenced_timeout::provision_pending_recovery::lookup_branches_on_absence_error_and_the_returned_window
}

pub fn check_provider_error_is_the_same_error(pending: PendingRequest, error: &u8) {
    let recovered = provision_pending_lookup(PendingLookup::<u8, u8>::Recovered { pending, found: Err(error) });
    let reserved = provision_pending_lookup(PendingLookup::<u8, u8>::Reserved { pending, reserved: Err(error) });
    assert(recovered == LookupAction::Failed(error));
    assert(reserved == LookupAction::Failed(error));
}

pub fn check_duplicate_window_is_refused_before_the_receipt(view: WindowAdmission<u8>)
    requires not_new(view),
{
    let action = provision_window_admission(view);
    assert(action == AdmissionAction::Invalid(NOT_NEW));
}

pub fn check_adjacent_window_keeps_coverage_start(view: WindowAdmission<u8>)
    requires !not_new(view), receipt_ok_spec(view.request, view.receipt, view.current), view.current matches Some(prior) && prior.runtime_generation == view.receipt.runtime_generation,
{
    assert(coverage_start_of(view) == view.coverage_start);
    assert(adopted(view, view.coverage_start, view.receipt));
}

pub fn check_same_generation_gap_differs(view: WindowAdmission<u8>)
    requires !not_new(view), view.current matches Some(prior) && prior.runtime_generation == view.request.runtime_generation && view.receipt.covered_from > prior.covered_until,
{
    let action = provision_window_admission(view);
    assert(!receipt_ok_spec(view.request, view.receipt, view.current));
    assert(action == AdmissionAction::Invalid(DIFFERS));
}

pub fn check_same_generation_overlap_differs(view: WindowAdmission<u8>)
    requires !not_new(view), view.current matches Some(prior) && prior.runtime_generation == view.request.runtime_generation && view.receipt.covered_from < prior.covered_until,
{
    let action = provision_window_admission(view);
    assert(!receipt_ok_spec(view.request, view.receipt, view.current));
    assert(action == AdmissionAction::Invalid(DIFFERS));
}

pub fn check_foreign_overlap_differs(view: WindowAdmission<u8>)
    requires !not_new(view), view.current matches Some(prior) && prior.runtime_generation != view.receipt.runtime_generation && view.receipt.covered_from < prior.covered_until,
{
    let action = provision_window_admission(view);
    assert(!receipt_ok_spec(view.request, view.receipt, view.current));
    assert(action == AdmissionAction::Invalid(DIFFERS));
}

}
