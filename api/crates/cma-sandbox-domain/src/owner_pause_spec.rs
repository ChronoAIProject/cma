verus! {

pub closed spec fn credit_pause_episode_facts(episode: &CreditPauseEpisode<'_>)
    -> (Seq<char>, Seq<char>, u64)
{
    (episode.person@, episode.service@, episode.restricted_since_revision)
}

pub open spec fn credit_pause_cause_rule(
    person: &str,
    service: &str,
    standing_revision: u64,
    episode: Option<u64>,
    result: Option<OwnerPauseCause<'_>>,
) -> bool {
    let admitted = episode.is_some() && 0 < episode.unwrap() <= standing_revision;
    match result {
        Some(OwnerPauseCause::CreditStop(cause)) => {
            admitted && credit_pause_episode_facts(&cause) == (person@, service@, episode.unwrap())
        },
        None => !admitted,
    }
}

pub open spec fn credit_pause_key_rule(
    episode: &CreditPauseEpisode<'_>,
    result: (&str, &str, u64),
) -> bool {
    credit_pause_episode_facts(episode) == (result.0@, result.1@, result.2)
}

pub open spec fn credit_pause_episode_matches_rule(
    left: OwnerPauseCause<'_>, right: OwnerPauseCause<'_>, equal: bool,
) -> bool {
    let OwnerPauseCause::CreditStop(left) = left;
    let OwnerPauseCause::CreditStop(right) = right;
    equal <==> credit_pause_episode_facts(&left) == credit_pause_episode_facts(&right)
}

pub open spec fn credit_pause_target_rule(
    target: CreditPauseCoordinates<'_>,
    observed: Option<CreditPauseSnapshot<'_>>,
    accepted: bool,
) -> bool {
    accepted <==> (observed matches Some(sandbox)
        && (sandbox.payer@, sandbox.sandbox@, sandbox.created_at@)
            == (target.payer@, target.sandbox@, target.created_at@)
        && sandbox.status is Active && sandbox.retired_at.is_none()
        && (sandbox.generation matches Some(generation)
            && generation == target.generation && generation > 0
            && sandbox.generation_high_water == generation))
}

pub open spec fn credit_interrupt_target_rule(
    target: CreditInterruptCoordinates<'_>,
    observed: CreditInterruptSnapshot<'_>,
    accepted: bool,
) -> bool {
    accepted <==> ((observed.payer@, observed.sandbox@, observed.agent@, observed.created_at@)
        == (target.payer@, target.sandbox@, target.agent@, target.created_at@)
        && (observed.generation matches Some(generation)
            && generation == target.generation && generation > 0)
        && (observed.active_turn matches Some(turn) && turn == target.turn && turn > 0))
}

pub open spec fn credit_interrupt_action_target_rule(
    payer: &str, sandbox: &str, action: &CreditStopAction,
    observed: CreditInterruptSnapshot<'_>, accepted: bool,
) -> bool {
    accepted <==> (action matches CreditStopAction::Interrupt {
        agent, agent_created_at, agent_runtime_generation, turn,
    } && ((observed.payer@, observed.sandbox@, observed.agent@, observed.created_at@)
        == (payer@, sandbox@, agent.0@, agent_created_at@)
        && (observed.generation matches Some(generation)
            && generation == *agent_runtime_generation && generation > 0)
        && (observed.active_turn matches Some(sequence) && sequence == *turn && sequence > 0)))
}

pub open spec fn credit_interrupt_retry_rule(
    status: CreditInterruptStatus,
    rejection: Option<CreditInterruptRejection>,
    dispatch_absent: bool,
    lease_absent: bool,
    observation_absent: bool,
    reconciliation_park_absent: bool,
    cutoff_absent: bool,
    retry: bool,
) -> bool {
    retry <==> (status is Failed && dispatch_absent && lease_absent && observation_absent && reconciliation_park_absent && cutoff_absent
        && (rejection is Some)
        && (rejection.unwrap() is AuthorityRevoked || rejection.unwrap() is QueueTimeout))
}

#[verifier::prophetic]
pub open spec fn credit_dispatch_route_rule<'a, T, F: FnOnce(&'a T, &'a T) -> bool>(
    reservation_marker: bool,
    dispatch_marker: bool,
    fence: Option<&'a T>,
    retained: Option<Option<&'a T>>,
    equal: F,
    route: CreditDispatchRoute,
) -> bool {
    let marked = reservation_marker || dispatch_marker;
    match (fence, retained) {
        (None, None) if !marked => route is Ordinary,
        (_, None) => route is ReadReservation,
        (Some(issued), Some(Some(observed))) if marked => match route {
            CreditDispatchRoute::Credit => equal.ensures((observed, issued), true),
            CreditDispatchRoute::Refuse => equal.ensures((observed, issued), false),
            _ => false,
        },
        _ => route is Refuse,
    }
}

#[verifier::prophetic]
pub open spec fn credit_comparison_one_answer<'a, T, F: FnOnce(&'a T, &'a T) -> bool>(
    compare: F, pair: (&'a T, &'a T),
) -> bool {
    compare.requires(pair) && !(compare.ensures(pair, true) && compare.ensures(pair, false))
}

#[verifier::prophetic]
pub open spec fn credit_dispatch_route_one_answer<'a, T, F: FnOnce(&'a T, &'a T) -> bool>(
    reservation_marker: bool, dispatch_marker: bool,
    fence: Option<&'a T>, retained: Option<Option<&'a T>>, equal: F,
) -> bool {
    (reservation_marker || dispatch_marker) ==> match (fence, retained) {
        (Some(issued), Some(Some(observed))) => credit_comparison_one_answer(equal, (observed, issued)),
        _ => true,
    }
}

pub open spec fn credit_dispatch_write_rule(matched: u64, accepted: bool) -> bool {
    accepted <==> matched == 1
}

pub open spec fn credit_cohort_lineage(
    payer: &str, sandbox: &str, member: CreditPauseCohortMember<'_>,
) -> bool {
    member.payer@ == payer@ && member.sandbox@ == sandbox@
}

pub open spec fn credit_cohort_same_birth(
    birth: CreditPauseAgentBirth<'_>, receipt: CreditPauseAgentBirth<'_>,
) -> bool {
    birth.agent@ == receipt.agent@ && birth.created_at@ == receipt.created_at@
}

pub open spec fn credit_cohort_has_birth(
    members: Seq<CreditPauseCohortMember<'_>>, receipt: CreditPauseAgentBirth<'_>, end: int,
) -> bool {
    exists|k: int| 0 <= k < end && credit_cohort_same_birth((#[trigger] members[k]).birth, receipt)
}

pub open spec fn credit_pause_cohort_rule(
    payer: &str,
    sandbox: &str,
    members: Seq<CreditPauseCohortMember<'_>>,
    receipts: Seq<CreditPauseAgentBirth<'_>>,
    result: CreditPauseCohort,
) -> bool {
    let lineage = forall|k: int| 0 <= k < members.len() ==> credit_cohort_lineage(payer, sandbox, #[trigger] members[k]);
    let ready = forall|k: int| 0 <= k < members.len() ==> (#[trigger] members[k]).ready;
    let complete = forall|k: int| 0 <= k < receipts.len() ==> credit_cohort_has_birth(members, #[trigger] receipts[k], members.len() as int);
    &&& ((result is WrongLineage) <==> !lineage)
    &&& ((result is Pending) <==> (lineage && !(ready && complete)))
    &&& ((result is Ready) <==> (lineage && ready && complete))
}

pub open spec fn credit_turn_missing_generation(member: (Option<u64>, Option<u64>)) -> bool {
    member.0.is_some() && member.1.is_none()
}

pub open spec fn credit_active_turns_prefix(
    roster: Seq<(Option<u64>, Option<u64>)>, end: int,
) -> Seq<(usize, u64, u64)>
    decreases end
{
    if end <= 0 {
        Seq::empty()
    } else {
        let index = end - 1;
        let previous = credit_active_turns_prefix(roster, index);
        match roster[index] {
            (Some(turn), Some(generation)) => previous.push((index as usize, turn, generation)),
            _ => previous,
        }
    }
}

pub open spec fn credit_active_turns_rule(
    roster: Seq<(Option<u64>, Option<u64>)>, selected: Option<Vec<(usize, u64, u64)>>,
) -> bool {
    let incomplete = exists|i: int| 0 <= i < roster.len() &&
        credit_turn_missing_generation(#[trigger] roster[i]);
    match selected {
        None => incomplete,
        Some(turns) => !incomplete && turns@ == credit_active_turns_prefix(roster, roster.len() as int),
    }
}

pub open spec fn credit_drain_step_rule<R>(
    state: CreditDrainState,
    progress: CreditInterruptProgress<R>,
    step: CreditDrainStep<R>,
) -> bool {
    match step {
        CreditDrainStep::Continue(next, Some(receipt)) =>
            next == state && progress == CreditInterruptProgress::Settled(receipt),
        CreditDrainStep::Continue(next, None) =>
            next is Pending && progress is Pending,
        CreditDrainStep::TargetChanged => progress is TargetChanged,
        CreditDrainStep::StandingUnconfirmed => progress is StandingUnconfirmed,
    }
}

pub open spec fn revive_may_write_rule(
    status: SandboxStatus,
    phase: Option<OpExecPhase>,
    has_runtime: bool,
    resume_pause: bool,
    result: bool,
) -> bool {
    result == (matches!(status, SandboxStatus::Paused)
        || (matches!(status, SandboxStatus::Pausing)
            && matches!(phase, Some(OpExecPhase::Executing)) && has_runtime)
        || (matches!(status, SandboxStatus::Reviving)
            && phase.is_some() && resume_pause))
}

pub open spec fn credit_pause_agent_ready_rule(
    status: AgentStatus,
    turn: Option<u64>,
    timeout: bool,
    settled_work: bool,
    stop: bool,
    unresolved: bool,
    first_message: bool,
    result: bool,
) -> bool {
    result == (matches!(status, AgentStatus::Ready | AgentStatus::Paused)
        && turn.is_none() && !timeout && settled_work && !stop && !unresolved && !first_message)
}

}
