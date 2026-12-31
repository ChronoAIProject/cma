verus! {

pub open spec fn personal_claim_rule<T>(
    caller: CallerSubject<'_>, owner: StoredOwner<'_>, actor: StoredActor<'_>,
    continuation: Option<&T>, result: bool,
) -> bool {
    let direct_owner = match owner {
        StoredOwner::Person(subject) => subject@ == caller.0@,
        StoredOwner::Organization => false,
    };
    let direct_actor = match actor {
        StoredActor::Human(subject) => subject@ == caller.0@,
        StoredActor::Api { subject, delegation } => subject@ == caller.0@ && delegation is None,
        _ => false,
    };
    result <==> continuation is None && direct_owner && direct_actor
}

pub open spec fn admitted_claim_rule<'a, T, D, E>(
    checked: Result<&'a T, E>, dispatch: Option<&D>, result: ClaimAdmission<'a, T>,
) -> bool {
    match result {
        ClaimAdmission::Execute(claim) => checked == Ok(claim) && dispatch is None,
        ClaimAdmission::Conflict => checked is Err || dispatch is Some,
    }
}


pub open spec fn deferred_claim_rule<E, D>(
    checked: Result<(), E>,
    dispatch: Option<&D>,
    status: AgentResponseStatus,
    result: Result<(), DeferredClaimRefusal>,
) -> bool {
    let pending = status is Queued || status is InProgress || status is WaitingAction;
    &&& (result == Ok(())) <==> (checked is Ok && dispatch is None && pending)
    &&& (result == Err(DeferredClaimRefusal::Corrupt)) <==> (checked is Err)
    &&& (result == Err(DeferredClaimRefusal::Conflict)) <==> (checked is Ok && (dispatch is Some || !pending))
}

}
