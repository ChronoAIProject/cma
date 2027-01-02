verus! {

pub open spec fn restart_dispatch_step_rule<Row, Stored, Pin>(
    facts: &DispatchFacts<'_, Row, Stored, Pin>, step: DispatchStep<'_, Row, Stored, Pin>,
) -> bool {
    let held = (facts.fence matches Some(answer) && answer);
    let fenced = held && facts.owner_fenced;
    let read = fenced && (facts.row matches Some(Some(_)));
    let admitted = read && (facts.runtime matches Some(answer) && answer);
    let fresh = facts.stored is None;
    let permitted = admitted && (!fresh || (facts.credit matches Some(answer) && answer));
    let candidate = permitted && facts.pin is Some;
    let verified = candidate && (facts.matches matches Some(answer) && answer);
    &&& (step is CheckFence <==> facts.fence is None)
    &&& (step is FenceOwner <==> held && !facts.owner_fenced)
    &&& (step is ReadRow <==> fenced && facts.row is None)
    &&& (step is CheckRuntime <==> read && facts.runtime is None)
    &&& (step is CheckCredit <==> admitted && fresh && facts.credit is None)
    &&& (step is CreditRestricted <==> admitted && fresh && (facts.credit matches Some(answer) && !answer))
    &&& (step is Create <==> permitted && facts.pin is None && fresh)
    &&& (step is Decode <==> permitted && facts.pin is None && !fresh)
    &&& (step is CheckPin <==> candidate && facts.matches is None)
    &&& (step is Write <==> verified && facts.written is None)
    &&& (step is Pinned <==> verified && (facts.written matches Some(answer) && answer))
    &&& (step is Conflict <==> read && (facts.runtime matches Some(answer) && !answer)
        || candidate && (facts.matches matches Some(answer) && !answer))
    &&& (step is Unchanged <==> (facts.fence matches Some(answer) && !answer)
        || fenced && facts.row == Some(None) || verified && (facts.written matches Some(answer) && !answer))
    &&& (step matches DispatchStep::CheckRuntime(row) ==> facts.row == Some(Some(row)))
    &&& (step matches DispatchStep::Decode(pin) ==> facts.stored == Some(pin))
    &&& (step matches DispatchStep::CheckPin(pin) ==> facts.pin == Some(pin))
    &&& (step matches DispatchStep::Write(pin) ==> facts.pin == Some(pin))
    &&& (step matches DispatchStep::Pinned(pin) ==> facts.pin == Some(pin))
}

}
