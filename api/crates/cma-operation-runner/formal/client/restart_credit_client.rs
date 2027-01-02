use cma_operation_runner::fenced_timeout::restart_credit_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_dispatch_credit() {
    let missing = dispatch_credit(false, true, "owner", Some(None), Some(Err(2u8)));
    assert(missing is MissingParent); // checks restart_credit_rule with restart_credit_client::check_dispatch_credit in fenced_timeout::restart_credit::restart_credit_precedes_new_pin_build
    let unread = dispatch_credit(false, true, "owner", None, Some(Err(2u8)));
    assert(unread is ReadParent);
    proof {
        reveal_strlit("owner");
        reveal_strlit("other");
    }
    let foreign = dispatch_credit(false, true, "owner", Some(Some("other")), Some(Ok::<(), u8>(())));
    assert(foreign is OwnerConflict);
    let unchecked = dispatch_credit(false, true, "owner", Some(Some("owner")), None::<Result<(), u8>>);
    assert(unchecked is CheckStanding);
    let allowed = dispatch_credit(false, true, "owner", Some(Some("owner")), Some(Ok::<(), u8>(())));
    assert(allowed is Proceed);
    let bypass = dispatch_credit(true, true, "owner", Some(None), Some(Err(2u8)));
    assert(bypass is Proceed);
    let refused = dispatch_credit(false, true, "owner", Some(Some("owner")), Some(Err(2u8)));
    assert(refused == DispatchCredit::Refused(2u8));
    let no_standing = dispatch_credit(false, false, "owner", None, Some(Err(2u8)));
    assert(no_standing is Proceed);
}

}
