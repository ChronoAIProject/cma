verus! {

/// The late check or read has at most one result, with its value or its error.
#[verifier::prophetic]
pub open spec fn one_late<T, F: FnOnce() -> T>(late: F) -> bool {
    forall|one: T, other: T| #[trigger] late.ensures((), one) && #[trigger] late.ensures((), other) ==> one == other
}

/// The comparison of these two values has at most one answer.
#[verifier::prophetic]
pub open spec fn one_comparison<A, F: FnOnce(A, A) -> bool>(same: F, left: A, right: A) -> bool {
    !(same.ensures((left, right), true) && same.ensures((left, right), false))
}

/// The check of this value has at most one answer.
#[verifier::prophetic]
pub open spec fn one_judgement<A, F: FnOnce(A) -> bool>(check: F, value: A) -> bool {
    !(check.ensures((value,), true) && check.ensures((value,), false))
}

/// The late read of a text has at most one result, with its characters or its error.
#[verifier::prophetic]
pub open spec fn one_text<E, F: FnOnce() -> Result<String, E>>(read: F) -> bool {
    forall|one: Result<String, E>, other: Result<String, E>| #[trigger] read.ensures((), one) && #[trigger] read.ensures((), other)
        ==> match (one, other) { (Ok(a), Ok(b)) => a@ == b@, (Err(a), Err(b)) => a == b, _ => false }
}

pub open spec fn rollback_window_rule(phase: OpExecPhase, window: Option<&'static str>) -> bool {
    match window {
        Some(operator) => phase is FencingRollback && operator@ == "$gte"@,
        None => phase is Executing,
    }
}

#[verifier::prophetic]
pub open spec fn undispatched_step_rule<E, F: FnOnce() -> Result<bool, E>>(
    has_marker: Option<bool>, home_is_unbound: F, step: Result<UndispatchedStep, E>,
) -> bool {
    match has_marker {
        None => step == Ok::<_, E>(UndispatchedStep::Refuse),
        Some(false) => step == Ok::<_, E>(UndispatchedStep::Confirm),
        Some(true) => match step {
            Ok(UndispatchedStep::ReadClaims) => home_is_unbound.ensures((), Ok(true)),
            Ok(UndispatchedStep::Refuse) => home_is_unbound.ensures((), Ok(false)),
            Ok(UndispatchedStep::Confirm) => false,
            Err(error) => home_is_unbound.ensures((), Err(error)),
        },
    }
}

pub open spec fn publication_time_rule<E>(
    stored: Option<Result<&str, E>>, proposed: &str, time: Result<&str, E>,
) -> bool {
    match stored {
        None => time == Ok::<&str, E>(proposed),
        Some(stored) => time == stored,
    }
}

pub open spec fn settled_work_rule<A, X, R, L>(
    current: CreateWork<A, X, R, L>, ready_at: String, settled: CreateWork<A, X, R, L>,
) -> bool {
    &&& settled.authority_protocol == current.authority_protocol
    &&& settled.execution == current.execution
    &&& settled.prepared_installation_digest == current.prepared_installation_digest
    &&& settled.next_fence == current.next_fence
    &&& settled.ready_at == ready_at
    &&& settled.attempts == 0
    &&& settled.lease is None && settled.retirement_credential_recovery is None
}

pub open spec fn prepared_child_fence_rule(create_origin: u64, fence: u64) -> bool {
    fence as int == if create_origin == 1 { 1 } else if create_origin >= 3 { create_origin - 1 } else { 2 }
}

pub open spec fn prepared_workspace_rule(
    lease: PreparedLease<'_>, operation_id: &str, create_origin: u64, own: bool,
) -> bool {
    own <==> lease.operation_id@ == operation_id@ && lease.kind is CreateWorkspace
        && lease.fence == lease.origin_fence && prepared_child_fence_rule(create_origin, lease.fence)
        && lease.phase is Executing
}

pub open spec fn untouched_start(agent: StartingAgent) -> bool {
    agent.status is Starting && !agent.stop_requested && !agent.has_conversation && !agent.has_runtime_generation
}

#[verifier::prophetic]
pub open spec fn unpublished_agent_rule<F: FnOnce() -> bool>(
    agent: StartingAgent, holds_lease: F, unpublished: bool,
) -> bool {
    if unpublished {
        holds_lease.ensures((), true) && untouched_start(agent)
    } else {
        holds_lease.ensures((), false) || !untouched_start(agent)
    }
}

#[verifier::prophetic]
pub open spec fn published_profile_rule<T, E, S: FnOnce(T, T) -> bool, F: FnOnce() -> Result<String, E>>(
    stored: T, expected: T, same: S, recorded_digest: &str, content_digest: F, profile: Result<PublishedProfile, E>,
) -> bool {
    match profile {
        Ok(PublishedProfile::Same) => same.ensures((stored, expected), true),
        Ok(PublishedProfile::Changed) => same.ensures((stored, expected), false)
            && exists|digest: String| #[trigger] content_digest.ensures((), Ok(digest)) && digest@ == recorded_digest@,
        Ok(PublishedProfile::Corrupt) => same.ensures((stored, expected), false)
            && exists|digest: String| #[trigger] content_digest.ensures((), Ok(digest)) && digest@ != recorded_digest@,
        Err(error) => same.ensures((stored, expected), false) && content_digest.ensures((), Err(error)),
    }
}

#[verifier::prophetic]
pub open spec fn answered_home_rule<H, S: FnOnce(H, H) -> bool>(
    accepted: bool, answered: H, home: H, same: S, own: bool,
) -> bool {
    if own {
        accepted && same.ensures((answered, home), true)
    } else {
        !accepted || same.ensures((answered, home), false)
    }
}

#[verifier::prophetic]
pub open spec fn home_write_rule<A, F: FnOnce(A) -> bool>(
    answer: Option<A>, is_own: F, plan: HomeWritePlan<A>,
) -> bool {
    match plan {
        HomeWritePlan::EitherMarker => answer is None,
        HomeWritePlan::SingleMarker(stored) => answer == Some(stored) && is_own.ensures((stored,), true),
        HomeWritePlan::Refuse => answer matches Some(refused) && is_own.ensures((refused,), false),
    }
}

pub open spec fn late_answer_rule(written: Option<TransitionOutcome>, kept: bool) -> bool {
    kept <==> written != Some(TransitionOutcome::Applied)
}

pub open spec fn late_answer_result_rule<T>(
    written: Result<TransitionOutcome, T>, retained: TransitionOutcome, answer: Result<TransitionOutcome, T>,
) -> bool {
    answer == if retained is Superseded { Ok::<_, T>(TransitionOutcome::Superseded) } else { written }
}

pub open spec fn cold_progress_is_valid(progress: ColdProgress<'_>) -> bool {
    &&& progress.phase is Executing
    &&& progress.next_sandbox_id@ == progress.sandbox_id@
    &&& progress.next_status is Provisioning
    &&& progress.next_revision == progress.stored_revision + 1
    &&& progress.next_runtime matches Some(runtime) ==>
        crate::create_rollback::cold_receiver_rules::receiver_runtime_rule(runtime, progress.runtime_generation, true)
}

pub open spec fn cold_progress_rule(progress: ColdProgress<'_>, window: Option<&'static str>) -> bool {
    match window {
        Some(operator) => cold_progress_is_valid(progress) && operator@ == "$lt"@,
        None => !cold_progress_is_valid(progress),
    }
}

pub open spec fn release_route_rule<R>(release: Option<R>, has_lanes: bool, route: ReleaseRoute<R>) -> bool {
    &&& route.initial_home == (release is Some)
    &&& route.fenced == if has_lanes { release } else { None }
}

pub open spec fn progress_next_rule(step: ProgressStep, attempt: usize, attempts: usize, next: ProgressNext) -> bool {
    let may_repeat = attempt + 1 < attempts;
    match step {
        ProgressStep::Failed { transient } =>
            next == if transient && may_repeat { ProgressNext::TryAgain } else { ProgressNext::ReturnFailure },
        ProgressStep::Written(outcome) =>
            next == if outcome is Applied { ProgressNext::Commit } else { ProgressNext::ReturnRefusal },
        ProgressStep::Refused => next is ReturnRefusal,
        ProgressStep::Committed => next is Applied,
        ProgressStep::CommitAborted =>
            next == if may_repeat { ProgressNext::TryAgain } else { ProgressNext::Unresolved },
        ProgressStep::CommitUncertain => next is Unresolved,
    }
}

/// The Home has one reading, and only for a recorded marker.
#[verifier::prophetic]
pub open spec fn undispatched_step_answers<E, F: FnOnce() -> Result<bool, E>>(has_marker: Option<bool>, home_is_unbound: F) -> bool {
    has_marker == Some(true) ==> home_is_unbound.requires(()) && one_late(home_is_unbound)
}

/// The profiles have one comparison, and the content of a different one has one digest.
#[verifier::prophetic]
pub open spec fn published_profile_answers<T, E, S: FnOnce(T, T) -> bool, F: FnOnce() -> Result<String, E>>(
    stored: T, expected: T, same: S, content_digest: F,
) -> bool {
    &&& same.requires((stored, expected)) && one_comparison(same, stored, expected)
    &&& same.ensures((stored, expected), false) ==> content_digest.requires(()) && one_text(content_digest)
}

}
