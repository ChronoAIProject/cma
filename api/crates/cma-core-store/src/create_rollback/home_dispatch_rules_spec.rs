verus! {

/// The comparison of these two values has at most one answer.
#[verifier::prophetic]
pub open spec fn one_comparison<A, F: FnOnce(A, A) -> bool>(same: F, left: A, right: A) -> bool {
    !(same.ensures((left, right), true) && same.ensures((left, right), false))
}

pub open spec fn home_request_owner_rule(requested: &str, sandbox: &str, own: bool) -> bool {
    own <==> requested@ == sandbox@
}

pub open spec fn home_send_window_rule(phase: OpExecPhase, window: Option<&'static str>) -> bool {
    &&& (window is Some) == (phase is Executing)
    &&& window matches Some(operator) ==> operator@ == "$lt"@
}

pub open spec fn home_expiry_window_rule(
    kind: MajorOpKind, native_volume: bool, window: Option<&'static str>,
) -> bool {
    &&& (window is Some) == (kind is ProvisionSandbox && !native_volume)
    &&& window matches Some(operator) ==> operator@ == "$gte"@
}

pub open spec fn home_unbound_rule(home: HomeAttachments, unbound: bool) -> bool {
    !unbound == (home.released || home.has_receipt || home.has_native_pool || home.native_volume)
}

/// With a recorded origin the Home is read, and the reader has at most one result.
#[verifier::prophetic]
pub open spec fn one_home_read<O, H, E, F: FnOnce() -> Result<(HomeAttachments, H), E>>(origin: Option<O>, read_home: F) -> bool {
    origin is Some ==> {
        &&& read_home.requires(())
        &&& forall|first: Result<(HomeAttachments, H), E>, second: Result<(HomeAttachments, H), E>|
            #[trigger] read_home.ensures((), first) && #[trigger] read_home.ensures((), second) ==> first == second
    }
}

#[verifier::prophetic]
pub open spec fn unanswered_home_rule<O, H, E, F: FnOnce() -> Result<(HomeAttachments, H), E>>(
    origin: Option<O>, read_home: F, home: Result<Option<H>, E>,
) -> bool {
    match origin {
        None => home == Ok::<Option<H>, E>(None),
        Some(_) => exists|read: Result<(HomeAttachments, H), E>| #[trigger] read_home.ensures((), read)
            && match read {
                Err(error) => home == Err::<Option<H>, E>(error),
                Ok((attachments, stored)) => exists|unbound: bool| #[trigger] home_unbound_rule(attachments, unbound)
                    && home == Ok::<Option<H>, E>(if unbound { Some(stored) } else { None }),
            },
    }
}

/// The dispatch is compared first. The origin is compared only after a match. Each comparison has at most one answer.
#[verifier::prophetic]
pub open spec fn one_original_sender<D, F: Fn(D, D) -> bool>(dispatch: Option<D>, origin: Option<D>, single: D, same: F) -> bool {
    dispatch is Some && origin is Some ==> {
        &&& same.requires((dispatch->0, single)) && one_comparison(same, dispatch->0, single)
        &&& same.ensures((dispatch->0, single), true) ==>
            same.requires((origin->0, single)) && one_comparison(same, origin->0, single)
    }
}

#[verifier::prophetic]
pub open spec fn original_send_rule<D, F: Fn(D, D) -> bool>(
    dispatch: Option<D>, origin: Option<D>, single: D, same: F, retained: bool,
) -> bool {
    match (dispatch, origin) {
        (Some(sent), Some(sender)) => if retained {
            same.ensures((sent, single), true) && same.ensures((sender, single), true)
        } else {
            same.ensures((sent, single), false) || same.ensures((sender, single), false)
        },
        _ => !retained,
    }
}

/// The marker is compared with the plain form first, and with the single form only when it differs. Each comparison has at most one answer.
#[verifier::prophetic]
pub open spec fn one_marker_form<D, F: Fn(D, D) -> bool>(observed: Option<D>, plain: D, single: D, same: F) -> bool {
    observed is Some ==> {
        &&& same.requires((observed->0, plain)) && one_comparison(same, observed->0, plain)
        &&& same.ensures((observed->0, plain), false) ==>
            same.requires((observed->0, single)) && one_comparison(same, observed->0, single)
    }
}

#[verifier::prophetic]
pub open spec fn home_marker_rule<D, F: Fn(D, D) -> bool>(
    observed: Option<D>, plain: D, single: D, same: F, marker: HomeMarker,
) -> bool {
    match observed {
        None => marker is Foreign,
        Some(stored) => match marker {
            HomeMarker::Plain => same.ensures((stored, plain), true),
            HomeMarker::Single => same.ensures((stored, plain), false) && same.ensures((stored, single), true),
            HomeMarker::Foreign => same.ensures((stored, plain), false) && same.ensures((stored, single), false),
        },
    }
}

pub open spec fn home_marker_sent_rule(marker: HomeMarker, sent: bool) -> bool {
    !sent == (marker is Foreign)
}

pub open spec fn home_replay_rule<A>(marker: HomeMarker, answer: Option<A>, step: HomeReplayStep<A>) -> bool {
    match step {
        HomeReplayStep::Refuse => marker is Foreign,
        HomeReplayStep::Observe => !(marker is Foreign) && answer is None,
        HomeReplayStep::ReadAnswer(read) => !(marker is Foreign) && answer == Some(read),
    }
}

/// The answer is valid and names this operation, so its request is compared.
pub open spec fn home_answer_is_compared<R, S>(answer: HomeAnswer<'_, R, S>, sent: SentHomeRequest<'_, R, S>) -> bool {
    answer.is_valid && !answer.has_native_authority
        && answer.operation_id@ == sent.operation_id@ && sent.scope is Some
}

#[verifier::prophetic]
pub open spec fn home_answer_match_rule<R, S, F: FnOnce(R, R) -> bool, G: FnOnce(S, S) -> bool>(
    answer: HomeAnswer<'_, R, S>, sent: SentHomeRequest<'_, R, S>, same_request: F, same_scope: G, matches: bool,
) -> bool {
    if matches {
        &&& home_answer_is_compared(answer, sent)
        &&& same_request.ensures((answer.request, sent.request), true)
        &&& same_scope.ensures((sent.scope->0, answer.provider_scope), true)
    } else {
        ||| !home_answer_is_compared(answer, sent)
        ||| same_request.ensures((answer.request, sent.request), false)
        ||| same_scope.ensures((sent.scope->0, answer.provider_scope), false)
    }
}

pub open spec fn home_answer_custody_holds(custody: HomeAnswerCustody<'_>) -> bool {
    match custody {
        HomeAnswerCustody::Recorded(marker) => marker is Single,
        HomeAnswerCustody::Returned { requested_sandbox, sandbox } => requested_sandbox@ == sandbox@,
    }
}

#[verifier::prophetic]
pub open spec fn home_answer_rule<R, S, F: FnOnce(R, R) -> bool, G: FnOnce(S, S) -> bool>(
    custody: HomeAnswerCustody<'_>, answer: HomeAnswer<'_, R, S>, sent: SentHomeRequest<'_, R, S>,
    same_request: F, same_scope: G, accepted: bool,
) -> bool {
    if home_answer_custody_holds(custody) {
        home_answer_match_rule(answer, sent, same_request, same_scope, accepted)
    } else {
        !accepted
    }
}

/// The two comparisons of the store that a late answer uses.
pub open spec fn fence_compares(comparison: &'static str, left: int, right: int) -> bool {
    ||| comparison@ == "$eq"@ && left == right
    ||| comparison@ == "$gt"@ && left > right
}

/// The fence under which a row was admitted. A row without one uses its current fence.
pub open spec fn held_fence(admitted: Option<i64>, current: i64) -> int {
    match admitted {
        Some(admitted) => admitted as int,
        None => current as int,
    }
}

pub open spec fn failed_answer_accepted(
    plan: LateAnswerPlan, terminal: i64, admitted: Option<i64>, current: i64,
) -> bool {
    fence_compares(plan.failed_terminal, terminal as int, current as int)
        && fence_compares(plan.failed, held_fence(admitted, current), plan.origin as int)
}

pub open spec fn retiring_answer_accepted(
    plan: LateAnswerPlan, admitted: Option<i64>, current: i64,
) -> bool {
    fence_compares(plan.retiring, held_fence(admitted, current), plan.origin as int)
}

pub open spec fn late_answer_plan_rule(origin: i64, plan: LateAnswerPlan) -> bool {
    &&& forall|terminal: i64, admitted: Option<i64>, current: i64|
        #[trigger] failed_answer_accepted(plan, terminal, admitted, current)
            == (terminal == current && held_fence(admitted, current) == origin)
    &&& forall|admitted: Option<i64>, current: i64|
        #[trigger] retiring_answer_accepted(plan, admitted, current)
            == (held_fence(admitted, current) > origin)
}

pub open spec fn home_answer_write_rule(
    written: bool, custody_exists: bool, outcome: HomeAnswerWrite,
) -> bool {
    &&& (outcome is Applied) == written
    &&& (outcome is Superseded) == !(written || custody_exists)
}

/// A compared answer has one comparison of its request, and for the same request one of its scope.
#[verifier::prophetic]
pub open spec fn home_match_answers<R, S, F: FnOnce(R, R) -> bool, G: FnOnce(S, S) -> bool>(
    answer: HomeAnswer<'_, R, S>, sent: SentHomeRequest<'_, R, S>, same_request: F, same_scope: G,
) -> bool {
    &&& home_answer_is_compared(answer, sent) ==>
        same_request.requires((answer.request, sent.request)) && one_comparison(same_request, answer.request, sent.request)
    &&& home_answer_is_compared(answer, sent) && same_request.ensures((answer.request, sent.request), true) ==>
        same_scope.requires((sent.scope->0, answer.provider_scope)) && one_comparison(same_scope, sent.scope->0, answer.provider_scope)
}

/// The answer is compared only while the custody holds.
#[verifier::prophetic]
pub open spec fn home_acceptance_answers<R, S, F: FnOnce(R, R) -> bool, G: FnOnce(S, S) -> bool>(
    custody: HomeAnswerCustody<'_>, answer: HomeAnswer<'_, R, S>, sent: SentHomeRequest<'_, R, S>, same_request: F, same_scope: G,
) -> bool {
    home_answer_custody_holds(custody) ==> home_match_answers(answer, sent, same_request, same_scope)
}

} // verus!
