use cma::store::account_erasure::retirement_deferral::qualify_rules::{
    credential_qualification, direct_debt_action, qualification_scope, retirement_adoption_action,
    AdoptionAction, RetainedLease, RetirementScope,
};
use vstd::prelude::*;

verus! {

fn only_clear_local_custody_reads_the_seal() {
    let none = qualification_scope::<u64>(None, 17);
    let local = qualification_scope(Some(RetainedLease { lease: 49_u64, removal_held: false, shard: Some(17) }), 17);
    let held = qualification_scope(Some(RetainedLease { lease: 49_u64, removal_held: true, shard: Some(17) }), 17);
    let foreign = qualification_scope(Some(RetainedLease { lease: 49_u64, removal_held: false, shard: Some(18) }), 17);
    let unread = qualification_scope(Some(RetainedLease { lease: 49_u64, removal_held: false, shard: None }), 17);
    assert(none is Ready && (local matches RetirementScope::ReadSeal(49)) && held is Blocked && foreign is Blocked && unread is Blocked); // checks erasure_retirement_qualification_scope_rule with only_clear_local_custody_reads_the_seal in store::account_erasure::retirement_deferral::qualify_rules_tests::retirement_qualification_retains_the_exact_local_lease
}

fn no_credentials_go_to_debts_and_unfenced_credentials_hold() {
    let closed_seal = credential_qualification(false, None, Some(1));
    let refused = credential_qualification(false, Some(false), Some(1));
    let observe = credential_qualification(true, None, Some(1));
    let clear = credential_qualification(true, Some(false), None);
    let settled = credential_qualification(true, Some(false), Some(1));
    let unfenced = credential_qualification(true, Some(true), None);
    let zero = credential_qualification(true, Some(true), Some(0));
    let fenced = credential_qualification(true, Some(true), Some(1));
    assert(closed_seal is Blocked && refused is Blocked && observe is ReadCredentials && clear is ReadDebts && settled is ReadDebts && unfenced is Blocked && zero is Blocked && fenced is ReadLateKey); // checks erasure_retirement_credential_qualification_rule with no_credentials_go_to_debts_and_unfenced_credentials_hold in store::account_erasure::retirement_deferral::qualify_rules_tests::a_required_credential_needs_a_positive_issuance_fence
}


fn only_a_prepared_adoption_with_a_settled_receipt_continues() {
    let prepared = retirement_adoption_action::<u8>(true, None);
    let foreign = retirement_adoption_action::<u8>(false, None);
    let pending = retirement_adoption_action(true, Some(Ok::<_, u8>(false)));
    let settled = retirement_adoption_action(true, Some(Ok::<_, u8>(true)));
    let error = retirement_adoption_action(true, Some(Err(7_u8)));
    let bypassed_error = retirement_adoption_action(false, Some(Err(7_u8)));
    let ghost same_error = error matches AdoptionAction::Driver(value) && value == 7;
    assert(prepared is ReadReceipt && foreign is Blocked && pending is Blocked && settled is NextDebt && same_error && bypassed_error is Blocked); // checks erasure_retirement_adoption_rule with only_a_prepared_adoption_with_a_settled_receipt_continues in store::account_erasure::retirement_deferral::qualify_rules_tests::only_a_settled_prepared_adoption_advances_the_debt_scan
}

fn only_a_scalar_owned_settlement_advances_without_adoption() {
    let settled = direct_debt_action(Some("local"), Some("owner"), Some("settled"), "local", "owner");
    let pending = direct_debt_action(Some("local"), Some("owner"), Some("pending"), "local", "owner");
    let foreign = direct_debt_action(Some("local"), Some("pool"), Some("settled"), "local", "owner");
    let bad_owner = direct_debt_action(Some("local"), None, Some("settled"), "local", "owner");
    let bad_status = direct_debt_action(Some("local"), Some("owner"), None, "local", "owner");
    let foreign_sandbox = direct_debt_action(Some("foreign"), Some("owner"), Some("settled"), "local", "owner");
    assert(settled is NextDebt && pending is ReadAdoption && foreign is ReadAdoption && bad_owner is Blocked && bad_status is Blocked && foreign_sandbox is Blocked); // checks erasure_direct_retirement_debt_rule with only_a_scalar_owned_settlement_advances_without_adoption in store::account_erasure::retirement_deferral::qualify_rules_tests::only_a_scalar_owned_settlement_advances_without_adoption
}

}
