use cma_usage::receipt_authority::{allocation_receipt_key, retained_receipt_owner, LiveReceiptOwner};
use vstd::prelude::*;

verus! {

pub fn check_receipt_key(principal: &str, sandbox: &str) {
    let direct = allocation_receipt_key(true, false, principal, sandbox);
    assert(direct is Ok);
    let direct = direct.unwrap();
    assert(direct.sandbox@ == sandbox@);
    assert(direct.owner matches Some(owner) && owner@ == principal@); // checks receipt_scope_rule as allocation_receipt_key with check_receipt_key in receipt_authority::tests::receipt_queries_follow_exact_retained_and_live_authority
    let admin = allocation_receipt_key(true, true, principal, sandbox).unwrap();
    assert(admin.sandbox@ == sandbox@ && admin.owner.is_none());
    let disabled = allocation_receipt_key(false, true, principal, sandbox);
    assert(disabled is Err && disabled->Err_0 is ReceiptsDisabled);
}

pub fn check_live_owner() {
    proof {
        reveal_strlit("retained");
        reveal_strlit("changed");
        assert("retained"@ != "changed"@);
    }
    let retired = retained_receipt_owner("retained", LiveReceiptOwner::Absent);
    assert(retired matches Ok(owner) && owner@ == "retained"@);
    let scoped = retained_receipt_owner("retained", LiveReceiptOwner::Owner("retained"));
    assert(scoped matches Ok(owner) && owner@ == "retained"@);
    let denied = retained_receipt_owner("retained", LiveReceiptOwner::Owner("changed"));
    assert(denied is Err && denied->Err_0 is NotFound); // checks retained_receipt_owner_rule as retained_receipt_owner with check_live_owner in receipt_authority::tests::receipt_queries_follow_exact_retained_and_live_authority
    let unreadable = retained_receipt_owner("retained", LiveReceiptOwner::Unreadable);
    assert(unreadable is Err && unreadable->Err_0 is NotFound);
}

}
