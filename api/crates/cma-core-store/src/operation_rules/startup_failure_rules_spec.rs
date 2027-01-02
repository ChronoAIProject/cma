verus! {

pub open spec fn startup_terminal_proof_rule<Marker>(
    source: TerminalProofSource<Marker>, purge: Option<bool>, checkout: Option<bool>,
    write: TerminalProofWrite<Marker>,
) -> bool {
    let reserved = confirmed_fact(purge) && checkout is None;
    let retained = purge is None && confirmed_fact(checkout);
    match source {
        TerminalProofSource::Purged => if reserved {
            write is GuardPurge
        } else {
            write is Refuse
        },
        TerminalProofSource::CheckoutObservedOnPurge(marker) => if reserved {
            write == TerminalProofWrite::GuardPurgeAndKeepCheckout(marker)
        } else {
            write is Refuse
        },
        TerminalProofSource::RetainedCheckout(marker) => if retained {
            write == TerminalProofWrite::GuardRetainedCheckout(marker)
        } else {
            write is Refuse
        },
    }
}

pub open spec fn confirmed_fact(observed: Option<bool>) -> bool {
    observed matches Some(answer) && answer
}

pub open spec fn refused_fact(observed: Option<bool>) -> bool {
    observed matches Some(answer) && !answer
}

pub open spec fn startup_failure_apply_rule<Row, Bound, Agent, Projection, Event>(
    facts: &StartupFailure<'_, Row, Bound, Agent, Projection, Event>,
    step: StartupFailureStep<'_, Row, Bound, Agent, Projection, Event>,
) -> bool {
    let scope = facts.scope_current;
    let fence = scope && facts.fence == Some(FailureAuthority::Current);
    let row = fence && (facts.row matches Some(Some(_)));
    let proof_bound = row && (facts.proof matches Some(Some(_)));
    let same_agent = proof_bound && (facts.agent matches Some(Some(_)));
    let parents = same_agent && confirmed_fact(facts.parents_pinned);
    let original_command = parents && facts.command_checked;
    let prepared = original_command && facts.projection is Some;
    let guarded = prepared && facts.guarded == Some(FailureAuthority::Current);
    let agent = guarded && facts.agent_written;
    let worktree = agent && facts.worktree_written;
    let event = worktree && facts.event is Some;
    let command = event && facts.command_settled;
    &&& (step is CheckFence <==> scope && facts.fence is None)
    &&& (step is ReadRow <==> fence && facts.row is None)
    &&& (step is BindProof <==> row && facts.proof is None)
    &&& (step is CheckAgent <==> proof_bound && facts.agent is None)
    &&& (step is PinParents <==> same_agent && facts.parents_pinned is None)
    &&& (step is CheckCommand <==> parents && !facts.command_checked)
    &&& (step is BuildProjection <==> original_command && facts.projection is None)
    &&& (step is GuardWrite <==> prepared && facts.guarded is None)
    &&& (step is WriteAgent <==> guarded && !facts.agent_written)
    &&& (step is WriteWorktree <==> agent && !facts.worktree_written)
    &&& (step is AppendEvent <==> worktree && facts.event is None)
    &&& (step is SettleCommand <==> event && !facts.command_settled)
    &&& (step is EndLease <==> command && facts.ended is None)
    &&& (step matches StartupFailureStep::BindProof(row) ==> facts.row == Some(Some(row)))
    &&& (step matches StartupFailureStep::CheckAgent(bound) ==> facts.proof == Some(Some(bound)))
    &&& (step matches StartupFailureStep::PinParents(agent) ==> facts.agent == Some(Some(agent)))
    &&& (step matches StartupFailureStep::CheckCommand(agent) ==> facts.agent == Some(Some(agent)))
    &&& (step matches StartupFailureStep::BuildProjection(agent) ==> facts.agent == Some(Some(agent)))
    &&& (step matches StartupFailureStep::GuardWrite(projection) ==> facts.projection == Some(projection))
    &&& (step matches StartupFailureStep::WriteAgent(projection) ==> facts.projection == Some(projection))
    &&& (step matches StartupFailureStep::WriteWorktree(projection) ==> facts.projection == Some(projection))
    &&& (step matches StartupFailureStep::AppendEvent(projection) ==> facts.projection == Some(projection))
    &&& (step matches StartupFailureStep::SettleCommand(projection) ==> facts.projection == Some(projection))
    &&& (step matches StartupFailureStep::EndLease(projection, receipt) ==> facts.projection == Some(projection) && facts.event == Some(receipt))
    &&& (step matches StartupFailureStep::Answer(answer) ==>
        (!scope && answer is Superseded)
        || (scope && facts.fence == Some(answer) && !(answer is Current))
        || (fence && facts.row == Some(None) && answer is Superseded)
        || (row && facts.proof == Some(None) && answer is Superseded)
        || (proof_bound && facts.agent == Some(None) && answer is Superseded)
        || (same_agent && refused_fact(facts.parents_pinned) && answer is Superseded)
        || (prepared && facts.guarded == Some(answer) && !(answer is Current))
        || (command && facts.ended == Some(answer)))
}

}
