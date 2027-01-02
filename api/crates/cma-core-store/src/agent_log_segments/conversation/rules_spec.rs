verus! {

pub open spec fn conversation_source_rule<R>(source: &Source<R>, plan: SourcePlan) -> bool {
    &&& (plan.conversation <==> source is Conversation)
    &&& (plan.during_restart <==> source is Checkpoint)
    &&& (plan.ordinary <==> !(source is TurnPolicy))
    &&& (plan.installs is Live <==> source is Live)
    &&& (plan.installs is Settlement <==> source is StaleTurn || source is TurnPolicy)
}

pub open spec fn conversation_open_rule(during_restart: bool, status: AgentStatus, open: bool) -> bool {
    open <==> (status is Restarting ==> during_restart)
}

pub open spec fn conversation_writer_rule(segmented: bool, adoption: bool, uses: bool) -> bool {
    !uses <==> !segmented && !adoption
}

pub open spec fn conversation_capacity_rule(probe: CapacityProbe, answer: CapacityAnswer) -> bool {
    &&& (answer is Settle <==> probe is Exceeded)
    &&& (answer is Failed <==> probe is Failed)
}

pub open spec fn conversation_reserve_rule(settlement: bool, spliced: bool, capacity: AppendCapacity) -> bool {
    &&& (capacity is Normal <==> !settlement && !spliced)
    &&& !(capacity is Delete)
}

pub open spec fn conversation_splice_rule(before: usize, after: usize, spliced: bool) -> bool {
    spliced <==> after > before
}

pub open spec fn conversation_owner_rule(owned: bool, token: Option<&str>, agent: &str, fence: WriterFence) -> bool {
    &&& (fence is Unowned <==> !owned)
    &&& (fence is Held <==> owned && (token matches Some(token) && token@ == agent@))
}

pub open spec fn conversation_replay_rule(allowed: bool, stored: Option<&str>, update: &str, answers: bool) -> bool {
    answers <==> allowed && (stored matches Some(stored) && stored@ == update@)
}

pub open spec fn conversation_receipt_rule<P>(facts: &ReplayFacts<'_, P>, proof: ReplayProof) -> bool {
    let read = facts.segmented == Some(true) && facts.outcome is Some;
    &&& (proof is Proved <==> !facts.mutation || facts.segmented == Some(false) || read && facts.outcome->0 is Recorded)
    &&& (proof is Unproved <==> facts.mutation && read && facts.outcome->0 is Unknown)
}

pub open spec fn publication_request_rule<A, L, C, K>(
    request: PublicationRequest<'_, A, L, C, K>, named: ((u64, u64), RequestedFields<'_, A, L, C, K>),
) -> bool {
    let (at, fields) = named;
    &&& at == (request.revision, request.last_seq)
    &&& fields.0 == request.agent && fields.1 == request.logs && fields.2 == request.claim
    &&& fields.3 == request.revision && fields.4 == request.last_seq && fields.5 == request.generation
    &&& fields.6 == request.appended_at && fields.7 == request.capacity && fields.8 == request.checkpoint
}

pub open spec fn writer_fence_port_rule<P, T>(installed: Option<P>, token: T, result: Option<(P, T)>) -> bool {
    match installed {
        Some(port) => result == Some((port, token)),
        None => result is None,
    }
}

pub open spec fn passed_output_order_rule(effects: Seq<PassedOutputEffect>) -> bool {
    &&& effects.len() == 2
    &&& effects[0] is ConfirmChoice
    &&& effects[1] is CancelRevisions
}

}
