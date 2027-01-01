use crate::agent_log_segments::writer_commit::rules::publication_exact_value_rule;
use crate::compared::rules::{agree, one_answer};
use cma_sandbox_domain::status::agent_live;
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

/// The stored checkpoint belongs to a later Runtime. An Agent without a Runtime is before every stored one.
pub open spec fn superseded(stored: Option<u64>, current: Option<u64>) -> bool {
    stored is Some && (current is Some ==> current->0 < stored->0)
}

#[verifier::prophetic]
pub open spec fn checkpoint_open_rule<'a, A, E: Fn(&'a A, &'a A) -> bool>(reopening: bool, found: CurrentAgent<'a, A, E>, open: bool) -> bool {
    open <==> if reopening { agree(found.agent) } else {
        !(found.status is Restarting) && !superseded(found.stored_generation, found.generation)
    }
}

#[verifier::prophetic]
pub open spec fn checkpoint_reanchor_rule<'a, C, E: Fn(&'a C, &'a C) -> bool>(mutation: bool, moved: Option<&'a C>, next: &'a C, equal: E, reanchors: bool) -> bool {
    reanchors <==> !mutation && publication_exact_value_rule(moved, next, equal, true)
}

#[verifier::prophetic]
pub open spec fn checkpoint_unchanged_rule<'a, A, E, C, F>(agent: Compared<'a, A, A, E>, checkpoint: Compared<'a, C, C, F>, status: AgentStatus, unchanged: bool) -> bool
    where E: Fn(&'a A, &'a A) -> bool, F: Fn(&'a C, &'a C) -> bool
{
    unchanged <==> agree(agent) && agree(checkpoint) && agent_live(status, true)
}

pub open spec fn checkpoint_own_rule(updated: &str, current: &str, own: bool) -> bool {
    own <==> updated@ == current@
}

#[verifier::prophetic]
pub open spec fn checkpoint_work_rule<'a, C, A, E: Fn(&'a C, &'a A) -> bool>(work: CheckpointedWork<'a, C, A, E>, describes: bool) -> bool {
    describes <==> {
        &&& agree(work.checkpoint)
        &&& (!work.mutation ==> work.appended == 0 && !work.closes_turn)
    }
}

pub open spec fn log_checkpoint_write_rule(mutation: bool, writes_after: bool, write: CheckpointWrite) -> bool {
    &&& (write is OnReadRow <==> !mutation)
    &&& (write is AfterPublication <==> mutation && writes_after)
}

pub open spec fn checkpoint_once_rule<G, P>(authority: &Authority<G, P>, published: bool, accepted: bool) -> bool {
    accepted <==> (authority is StaleTurn || authority is TurnPolicy ==> published)
}

pub open spec fn checkpoint_settlement_rule<G, P>(authority: &Authority<G, P>, closed: bool, settles: bool) -> bool {
    settles <==> closed && (authority is Live || authority is StaleTurn)
}

}
