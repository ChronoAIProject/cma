use cma_conversation_service::handoff_recovery::{after_access, before_access};

verus! {

pub fn check_before_access(ready: bool) {
    let actual = before_access(ready);
    let unavailable = before_access(false);
    let authorized = before_access(true);
    assert(unavailable is OwnerNotReady && authorized is CheckAccess && (actual is CheckAccess <==> ready)); // checks before_access_rule with check_before_access in handoff_checks_owner_before_request_dispatch
}

pub fn check_after_access(authorized: bool, write_target: bool) {
    let actual = after_access(authorized, write_target);
    let refusal = after_access(false, true);
    let read = after_access(true, false);
    let edit = after_access(true, true);
    assert(refusal is ReturnRefusal && read is DispatchRead && edit is DispatchEdit && (actual is DispatchEdit <==> authorized && write_target)); // checks after_access_rule with check_after_access in handoff_checks_owner_before_request_dispatch
}

}
