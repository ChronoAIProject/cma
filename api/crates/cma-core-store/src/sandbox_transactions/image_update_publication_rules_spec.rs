verus! {

/// A late answer has one value.
#[verifier::prophetic]
pub open spec fn one_late<T, F: FnOnce() -> T>(late: F) -> bool {
    forall |left: T, right: T| #[trigger] late.ensures((), left) && #[trigger] late.ensures((), right) ==> left == right
}

#[verifier::prophetic]
pub open spec fn update_pauses_rule<F: FnOnce() -> bool>(
    kind: MajorOpKind, phase: OpExecPhase, proved: F, pauses: bool,
) -> bool {
    pauses <==> kind is UpdateSandboxImage && phase is FencingRollback && proved.ensures((), true)
}

#[verifier::prophetic]
pub open spec fn suspended_original_rule<F: FnOnce() -> bool>(
    suspended: (&str, &str), held: (&str, &str), generation: u64, leg: u64, unchanged: F, original: bool,
) -> bool {
    original <==> suspended.0@ == held.0@ && suspended.1@ == held.1@
        && (generation == leg || unchanged.ensures((), true))
}

pub open spec fn update_reopens_rule(kind: MajorOpKind, phase: OpExecPhase, rolled_back: bool, reopens: bool) -> bool {
    reopens <==> kind is UpdateSandboxImage
        && (if rolled_back { phase is FencingRollback } else { phase is Executing })
}

pub open spec fn continued_pause_sought_rule(refused: &Confirmed<()>, looks: bool) -> bool {
    looks <==> refused is StaleFence
}

pub open spec fn continued_pause_rule<T>(pause: Option<T>, answer: Confirmed<()>) -> bool {
    match pause {
        Some(_) => answer is Replayed,
        None => answer is StaleFence,
    }
}

pub open spec fn reopening_agent_rule(agent: (&str, &str), sandbox: (&str, &str), status: AgentStatus, reopens: bool) -> bool {
    reopens <==> agent.0@ == sandbox.0@ && agent.1@ == sandbox.1@ && status is Paused
}

pub open spec fn every_agent_reopens_rule(agents: Seq<((&str, &str), AgentStatus)>, sandbox: (&str, &str), reopens: bool) -> bool {
    reopens <==> forall |i: int| 0 <= i < agents.len()
        ==> reopening_agent_rule((#[trigger] agents[i]).0, sandbox, agents[i].1, true)
}

#[verifier::prophetic]
pub open spec fn complete_answer_rule<F: FnOnce() -> bool>(answered: usize, held: usize, same_deletions: F, complete: bool) -> bool {
    complete <==> answered == held && same_deletions.ensures((), true)
}

pub open spec fn anchor_recorded_rule(matched: u64, recorded: bool) -> bool {
    recorded <==> matched == 1
}

}
