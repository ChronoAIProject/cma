verus! {

pub open spec fn before_access_rule(ready: bool, result: RecoveryAction) -> bool {
    match result {
        RecoveryAction::OwnerNotReady => !ready,
        RecoveryAction::CheckAccess => ready,
        _ => false,
    }
}

pub open spec fn after_access_rule(authorized: bool, write_target: bool, result: RecoveryAction) -> bool {
    &&& (result is ReturnRefusal <==> !authorized)
    &&& (result is DispatchRead <==> authorized && !write_target)
    &&& (result is DispatchEdit <==> authorized && write_target)
}

}
