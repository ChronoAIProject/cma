verus! {

pub open spec fn checkpoint_authority_rule<G, P>(authority: &Authority<G, P>, plan: AuthorityPlan) -> bool {
    &&& (plan.replays <==> authority is Live || authority is Capacity)
    &&& (plan.settles_commands <==> authority is Live || authority is StaleTurn)
    &&& (plan.writes_after <==> authority is Reopen || authority is Capacity)
}

pub open spec fn checkpoint_source_rule<G, P, R>(authority: &Authority<G, P>, row: R, source: Source<R>) -> bool {
    source == match authority {
        Authority::Live => Source::Live(row),
        Authority::StaleTurn => Source::StaleTurn,
        Authority::TurnPolicy => Source::TurnPolicy,
        Authority::Reopen(_) | Authority::Capacity(_) => Source::Checkpoint,
    }
}

pub open spec fn checkpoint_open_rule(reopening: bool, agent: CurrentAgent, open: bool) -> bool {
    open <==> if reopening { agent.same } else { !agent.restarting && !agent.superseded }
}

pub open spec fn checkpoint_reanchor_rule(mutation: bool, same: bool, reanchors: bool) -> bool {
    reanchors <==> !mutation && same
}

pub open spec fn checkpoint_unchanged_rule(agent: bool, checkpoint: bool, live: bool, unchanged: bool) -> bool {
    unchanged <==> agent && checkpoint && live
}

pub open spec fn checkpoint_work_rule(work: CheckpointedWork, describes: bool) -> bool {
    describes <==> {
        &&& work.matches
        &&& work.mutation != Some(false)
        &&& (work.mutation is None ==> !work.appends && !work.closes_turn)
    }
}

pub open spec fn checkpoint_write_rule(mutation: bool, writes_after: bool, write: CheckpointWrite) -> bool {
    &&& (write is OnReadRow <==> !mutation)
    &&& (write is AfterPublication <==> mutation && writes_after)
}

pub open spec fn checkpoint_once_rule<G, P>(authority: &Authority<G, P>, published: bool, accepted: bool) -> bool {
    accepted <==> (authority is StaleTurn || authority is TurnPolicy ==> published)
}

}
