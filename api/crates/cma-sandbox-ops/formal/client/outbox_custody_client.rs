use cma_sandbox_ops::outbox_custody_rules::*;
use cma_types::{CompensationDebtKind, OutboxStatus};
use vstd::prelude::*;

verus! {

pub fn check_custody_write_route_rule() {
    let route = custody_write_route(OutboxStatus::Settled, Some("home_storage_release"), true);
    assert(route is CallerTransaction); // checks custody_write_route_rule with outbox_custody_client::check_custody_write_route_rule in outbox_custody::custody_preserves_abort_retry_and_exact_unknown_readback
    let ordinary = custody_write_route(OutboxStatus::Pending, Some("home_storage_release"), true);
    assert(ordinary is Ordinary);
}

pub fn check_custody_parent_effect_rule() {
    let outcome = custody_parent_effect(CompensationDebtKind::HomeStorageRelease, true);
    assert(outcome == Err(CustodyInvalidPayload::Home)); // checks custody_parent_effect_rule with outbox_custody_client::check_custody_parent_effect_rule in outbox_custody::custody_preserves_abort_retry_and_exact_unknown_readback
    let credential = custody_parent_effect(CompensationDebtKind::CredentialRevoke, false);
    assert(credential == Ok(CustodyParentEffect::Credential));
}

pub fn check_custody_write_matched_rule() {
    let multiple = custody_write_matched(2);
    assert(!multiple); // checks custody_write_matched_rule with outbox_custody_client::check_custody_write_matched_rule in outbox_custody::custody_fences_the_existing_parent_before_credential_finalization
    let one = custody_write_matched(1);
    assert(one);
}

pub fn check_custody_attempt_left_rule() {
    let last = custody_attempt_left(4, 5);
    assert(!last); // checks custody_attempt_left_rule with outbox_custody_client::check_custody_attempt_left_rule in outbox_custody::custody_preserves_abort_retry_and_exact_unknown_readback
    let penultimate = custody_attempt_left(3, 5);
    assert(penultimate);
}

pub fn check_custody_commit_route_rule(error: u16) {
    let route = custody_commit_route(CustodyCommit::Unknown(error), true);
    assert(route matches CustodyCommitRoute::ReadBack(original) && original == error); // checks custody_commit_route_rule with outbox_custody_client::check_custody_commit_route_rule in outbox_custody::custody_preserves_abort_retry_and_exact_unknown_readback
    let confirmed = custody_commit_route::<u16>(CustodyCommit::Confirmed, false);
    assert(confirmed is Applied);
}

pub fn check_custody_exact_readback_rule(error: u16) {
    let absent = custody_exact_readback(false, error);
    assert(absent == Err(error)); // checks custody_exact_readback_rule with outbox_custody_client::check_custody_exact_readback_rule in outbox_custody::custody_preserves_abort_retry_and_exact_unknown_readback
    let exact = custody_exact_readback(true, error);
    assert(exact is Ok);
}

pub fn check_custody_abort_route_rule(error: u16) {
    let route = custody_abort_route(CustodyStageAbort::Transient(error), false);
    assert(route matches CustodyAbortRoute::Fail(original) && original == error); // checks custody_abort_route_rule with outbox_custody_client::check_custody_abort_route_rule in outbox_custody::custody_preserves_abort_retry_and_exact_unknown_readback
    let retry = custody_abort_route(CustodyStageAbort::Transient(error), true);
    assert(retry is Retry);
}

pub fn check_custody_lineage_rule() {
    let supplement = custody_lineage(false, true);
    assert(supplement); // checks custody_lineage_rule with outbox_custody_client::check_custody_lineage_rule in outbox_custody::custody_fences_the_existing_parent_before_credential_finalization
    let empty = custody_lineage(false, false);
    assert(!empty);
}

pub fn check_custody_supplement_unlinked_rule() {
    let foreign = custody_supplement_unlinked(false);
    assert(foreign); // checks custody_supplement_unlinked_rule with outbox_custody_client::check_custody_supplement_unlinked_rule in outbox_custody::custody_fences_the_existing_parent_before_credential_finalization
    let admitted = custody_supplement_unlinked(true);
    assert(!admitted);
}

}
