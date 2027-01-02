verus! {

pub open spec fn lost_create_parent_rule<T>(
    sandbox: &str, parent: Option<(LostCreateParent<'_>, T)>, admitted: Option<T>,
) -> bool {
    &&& (admitted is Some <==> (parent matches Some(read) && read.0.sandbox@ == sandbox@ && read.0.managed
        && read.0.next_generation == Some(1u64) && !(read.0.current || read.0.pending)))
    &&& (admitted matches Some(row) ==> (parent matches Some(read) && read.1 == row))
}

pub open spec fn lost_create_intent_rule(
    create: LostCreate<'_>, intent: Option<LostIntent<'_>>, request: Option<LostRequest<'_>>,
) -> bool {
    &&& (request is Some <==> (intent matches Some(stored)
        && (stored.sandbox@, stored.owner@, stored.request_key@) == (create.sandbox@, create.owner@, create.request_key@)
        && stored.generation == 1 && stored.fence == create.origin_fence
        && stored.holder@.len() > 0 && stored.unknown && stored.request is Some
        && (create.lost is Predecessor ==> stored.fence < create.fence && stored.holder@ != create.member@)))
    &&& (request is Some ==> (intent matches Some(stored) && request->0.holder == stored.holder
        && stored.request == Some((request->0.provider, request->0.digest))))
}

pub open spec fn lost_create_guard_read_rule<T, E>(
    read: Result<T, GuardReadError<E>>, answer: GuardRead<T, E>,
) -> bool {
    match read {
        Ok(row) => answer == GuardRead::<T, E>::Row(row),
        Err(GuardReadError::Driver(error)) => answer == GuardRead::<T, E>::Driver(error),
        Err(GuardReadError::Invalid) => answer is Malformed,
        Err(_) => answer is Superseded,
    }
}

pub open spec fn lost_create_guard_rule(expected: &str, recorded: Option<&str>, named: bool) -> bool {
    named <==> (recorded matches Some(recorded) && recorded@ == expected@)
}

pub open spec fn lost_create_pending_rule(
    status: Option<&str>, resolved: bool, prepared: Option<(&str, &str)>, request: LostRequest<'_>, pending: bool,
) -> bool {
    pending <==> !resolved && (status matches Some(status) && status@ == "guard_pending"@)
        && (prepared matches Some(prepared) && prepared.0@ == request.provider@ && prepared.1@ == request.digest@)
}

pub open spec fn lost_create_issuer_rule(
    create: LostCreate<'_>, request: LostRequest<'_>, issuer: Option<&str>, fence: Option<i64>, proved: bool,
) -> bool {
    proved <==> (issuer matches Some(issuer) && issuer@ == request.holder@ && issuer@.len() > 0
        && (create.lost is Predecessor ==> issuer@ != create.member@))
        && (fence matches Some(fence) && create.origin_fence <= fence <= create.fence && fence >= 0
            && (create.lost is Predecessor ==> fence != create.fence))
}

pub open spec fn lost_create_unissued_rule(stored: bool, rolls_back: bool) -> bool {
    rolls_back <==> !stored
}

}
