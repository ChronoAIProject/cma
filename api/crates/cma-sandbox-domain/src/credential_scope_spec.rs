verus! {

#[verifier::prophetic]
pub open spec fn one_scope_fallback_answer<Output, Read: FnOnce(()) -> Output>(read: Read) -> bool {
    &&& read.requires(((),))
    &&& (exists|answer: Output| #[trigger] read.ensures(((),), answer))
    &&& (forall|left: Output, right: Output| #[trigger] read.ensures(((),), left)
        && #[trigger] read.ensures(((),), right) ==> left == right)
}

#[verifier::prophetic]
pub open spec fn selected_scope_connection_result<'a, Connection, Initial: FnOnce(()) -> Option<&'a Connection>>(
    scope: Option<Option<&'a Connection>>, initial: Initial, connection: Option<&'a Connection>,
) -> bool {
    match scope {
        Some(installed) => connection == installed,
        None => initial.ensures(((),), connection),
    }
}

#[verifier::prophetic]
pub open spec fn scope_generation_floor_result<Last: FnOnce(()) -> Option<u64>>(
    scope: Option<u64>, last_grant: Last, floor: u64,
) -> bool {
    match scope {
        Some(installed) => floor == installed,
        None => exists|recorded: Option<u64>| #[trigger] last_grant.ensures(((),), recorded)
            && match recorded {
                Some(recorded) => floor == recorded,
                None => floor == 0,
            },
    }
}

}
