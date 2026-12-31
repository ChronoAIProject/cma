use cma_sandbox_ops::outbox_prepared_home_rules::*;
use cma_types::OutboxStatus;
use vstd::prelude::*;

verus! {

pub fn check_prepared_home_origin_rule(sandbox: &str) {
    let origin = prepared_home_origin(sandbox);
    assert(origin.operation@ == "retire-prepared:"@ + sandbox@ && origin.write == 1 && origin.admitted == 1); // checks prepared_home_origin_rule with outbox_prepared_home_client::check_prepared_home_origin_rule in outbox_prepared_home::prepared_home_admission_reads_only_the_original_home
}

pub fn check_prepared_home_target_rule(request: &u8, receipt: &u8, name: &str, uid: &str) {
    let authority = PreparedHomeReceipt {
        receipt,
        native: Some(PreparedHomeNative { allocation: Some(name), uid }),
    };
    let selected = prepared_home_target(request, Some(authority));
    assert(selected matches Some(target) && target.request == request && target.receipt == receipt && target.allocation@ == name@ && target.uid@ == uid@); // checks prepared_home_target_rule with outbox_prepared_home_client::check_prepared_home_target_rule in outbox_prepared_home::prepared_home_admission_reads_only_the_original_home
    let missing = prepared_home_target::<u8, u8>(request, None);
    assert(missing is None);
}

pub fn check_prepared_home_settlement_rule() {
    let dead = prepared_home_settlement(Some(OutboxStatus::DeadLetter));
    assert(dead is Superseded); // checks prepared_home_settlement_rule with outbox_prepared_home_client::check_prepared_home_settlement_rule in outbox_prepared_home::prepared_home_settlement_preserves_identity_and_write_order
    let missing = prepared_home_settlement(None);
    assert(missing is Insert);
}

pub fn check_prepared_home_update_rule() {
    let many = prepared_home_update(2);
    assert(!many); // checks prepared_home_update_rule with outbox_prepared_home_client::check_prepared_home_update_rule in outbox_prepared_home::prepared_home_settlement_preserves_identity_and_write_order
    let one = prepared_home_update(1);
    assert(one);
}

pub fn check_prepared_home_adopted_rule() {
    let adopted = prepared_home_adopted(true);
    assert(adopted == Some(PreparedAllocationFence::Open)); // checks prepared_home_adopted_rule with outbox_prepared_home_client::check_prepared_home_adopted_rule in outbox_prepared_home::prepared_home_adoption_precedes_the_allocation_fence
    let unowned = prepared_home_adopted(false);
    assert(unowned is None);
}

pub fn check_prepared_home_reservation_rule() {
    let retained = prepared_home_reservation(Some("retired"));
    assert(retained is Fenced); // checks prepared_home_reservation_rule with outbox_prepared_home_client::check_prepared_home_reservation_rule in outbox_prepared_home::prepared_home_adoption_precedes_the_allocation_fence
    let absent = prepared_home_reservation(None);
    assert(absent is Missing);
}

}
