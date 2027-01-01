// The exact choices of a Restart that is rolled back.

verus! {

pub open spec fn restart_rollback_plan_rule(
    operation: MajorOpKind,
    phase: OpExecPhase,
    cause: Option<RollbackCause>,
    plan: Option<ReservationPlan>,
) -> bool {
    let live = ReservationGuard::LiveLease;
    plan == if !(operation is RestartAgent) {
        None::<ReservationPlan>
    } else {
        match (phase, cause) {
            (OpExecPhase::Executing, Some(RollbackCause::Deadline)) =>
                Some(ReservationPlan { guard: ReservationGuard::PastCutoff, extends: true }),
            (OpExecPhase::Executing, Some(RollbackCause::EffectRefused)) =>
                Some(ReservationPlan { guard: live, extends: true }),
            (OpExecPhase::FencingRollback, None) => Some(ReservationPlan { guard: live, extends: false }),
            _ => None,
        }
    }
}

pub open spec fn restart_rollback_fence_rule(fence: u64, authority: Option<u64>) -> bool {
    match authority {
        Some(authority) => authority == fence + 1,
        None => fence == u64::MAX,
    }
}

pub open spec fn restart_rollback_until_rule(now_ms: i64, lease_ms: i64, held_ms: i64, until: i64) -> bool {
    let sum = now_ms + lease_ms;
    let bounded = if sum > i64::MAX { i64::MAX as int } else if sum < i64::MIN { i64::MIN as int } else { sum };
    until == if bounded > held_ms { bounded } else { held_ms as int }
}

pub open spec fn restart_rollback_lease_rule<L>(outcome: TransitionOutcome, lease: L, held: Option<L>) -> bool {
    held == if outcome is Applied { Some(lease) } else { None::<L> }
}

pub open spec fn restart_rollback_reply_rule<R>(
    operation: MajorOpKind,
    phase: OpExecPhase,
    completed_at: Option<u64>,
    reply: Option<R>,
    admitted: Option<R>,
) -> bool {
    let reserved = operation is RestartAgent && phase is FencingRollback;
    admitted == if reserved && completed_at is Some { reply } else { None::<R> }
}

pub open spec fn restart_rollback_text(stored: Option<&str>, expected: &str) -> bool {
    stored matches Some(value) && value@ == expected@
}

#[verifier::prophetic]
pub open spec fn restart_rollback_stop_rule<F: FnOnce() -> bool>(
    rollback: &RolledBack<'_>,
    reserved: &StoredReservation<'_>,
    source: &RestartedFrom<'_>,
    reply: &StopReply<'_>,
    worktree_revision: u64,
    runtime: F,
    stopped: bool,
) -> bool {
    let effect = reply.effect;
    let reservation = {
        &&& source.operation@ == rollback.operation@
        &&& restart_rollback_text(reserved.operation, rollback.operation)
        &&& restart_rollback_text(reserved.effect, rollback.effect)
        &&& reserved.fence == Some(rollback.stored_fence)
        &&& reserved.authority == Some(rollback.stored_authority)
    };
    let stop = {
        &&& effect.authority_fence > rollback.fence
        &&& effect.live_processes == 0
        &&& effect.slot@ == rollback.agent@
        &&& effect.effect@ == rollback.effect@
        &&& effect.origin_fence == rollback.origin
        &&& restart_rollback_text(effect.workspace, rollback.workspace)
    };
    let same_origin = {
        &&& effect.sandbox@ == source.sandbox@
        &&& reply.generation == source.generation
        &&& reply.boot@ == source.boot@
        &&& reply.home@ == source.home@
        &&& worktree_revision == source.worktree_revision
        &&& restart_rollback_text(rollback.conversation, source.conversation)
    };
    if reservation && stop && same_origin {
        runtime.ensures((), stopped)
    } else {
        !stopped
    }
}

pub open spec fn restart_rollback_end_rule<W, E, P>(
    completion: Completion<TransitionOutcome, W, E, P>,
    end: RollbackEnd<W>,
) -> bool {
    end == match completion {
        Completion::Unchanged(outcome) => RollbackEnd::<W>::Answer(outcome),
        Completion::Committed(_) => RollbackEnd::<W>::Answer(TransitionOutcome::Applied),
        Completion::Unknown { write, .. } => RollbackEnd::ReadBack(write),
    }
}

pub open spec fn closed_stop_kept_rule(current: AgentStatus, next: AgentStatus, kept: bool) -> bool {
    kept <==> current is Restarting && next is Deleting
}

pub open spec fn closed_stop_time_rule(stored: &str, completed: &str, kept: Option<&str>) -> bool {
    match kept {
        Some(kept) => kept@ == stored@ && stored@ == completed@,
        None => stored@ != completed@,
    }
}

/// What the terms permit for a lease until this time and a deadline, at this time of the server.
pub open spec fn rollback_permitted(terms: GuardTerms, until_ms: int, deadline_ms: int, now_ms: int) -> bool {
    &&& until_ms > now_ms || terms.until_deadline && until_ms >= deadline_ms
    &&& terms.headroom_ms matches Some(headroom) ==> deadline_ms - headroom <= now_ms
}

pub open spec fn rollback_guard_rule(guard: ReservationGuard, headroom_ms: i64, terms: GuardTerms) -> bool {
    forall |until_ms: int, deadline_ms: int, now_ms: int| #[trigger] rollback_permitted(terms, until_ms, deadline_ms, now_ms) <==> match guard {
        ReservationGuard::LiveLease => until_ms > now_ms,
        ReservationGuard::PastCutoff => (until_ms > now_ms || until_ms >= deadline_ms) && now_ms >= deadline_ms - headroom_ms,
    }
}

}
