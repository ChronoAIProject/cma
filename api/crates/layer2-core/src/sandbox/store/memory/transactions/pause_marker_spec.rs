vstd::prelude::verus! {

use cma_sandbox_domain::lease::lease_facts;

pub open spec fn pause_rollback_publication_source_rule(
    status: SandboxStatus, stored: u64, requested: u64, source: PauseRollbackPublicationSource,
) -> bool {
    match source {
        PauseRollbackPublicationSource::StaleFence => stored > requested,
        PauseRollbackPublicationSource::Superseded => stored <= requested && status != SandboxStatus::Active && status != SandboxStatus::Pausing,
        PauseRollbackPublicationSource::Replay => stored <= requested && status == SandboxStatus::Active,
        PauseRollbackPublicationSource::Stage => stored <= requested && status == SandboxStatus::Pausing,
    }
}

pub open spec fn pause_rollback_cause_matches_rule(recorded: Option<RollbackCause>, requested: RollbackCause, result: bool) -> bool {
    result == (recorded == Some(requested))
}

pub open spec fn pause_cancellation_current_rule(
    recorded: Option<RollbackCause>, requested: RollbackCause,
    observed: ReceiverClaim<'_>, claim: ReceiverClaim<'_>, accepted: bool,
) -> bool {
    accepted <==> recorded == Some(requested)
        && cma_operation_runner::receiver::revive_operation_renewal_result(observed, claim, true)
}

pub open spec fn pause_rollback_cohort_matches_rule(recorded: (&str, u64), current: (&str, u64), result: bool) -> bool {
    result == ((recorded.0@, recorded.1) == (current.0@, current.1))
}

pub open spec fn pause_cause(cause: RollbackCause) -> bool {
    cause is Deadline || cause is EffectRefused
}

pub open spec fn pending_pause_cause(requested: Option<RollbackCause>, now_ms: i64, deadline_ms: i64) -> bool {
    requested is None || (requested is Some && requested->Some_0 is Deadline && now_ms < deadline_ms)
}

pub open spec fn pause_stored_marker_result(
    lease: &ActiveOpLease, now_ms: i64, stored: Option<RollbackCause>,
    requested: Option<RollbackCause>, result: PauseMarker,
) -> bool {
    let fields = lease_facts(lease);
    pause_marker_result(fields.7, fields.5, fields.6, now_ms, stored, requested, result)
}

pub open spec fn pause_cancellation_cause_result(
    observed: (&str, u64), event: (&str, u64), stored: Option<RollbackCause>, result: Option<RollbackCause>,
) -> bool {
    let exact = (observed.0@, observed.1) == (event.0@, event.1);
    &&& (result is Some <==> exact)
    &&& (exact && stored is Some ==> result == stored)
    &&& (exact && stored is None ==> result == Some(RollbackCause::EffectRefused))
}

pub open spec fn pause_cancellation_lease_result(
    before: &ActiveOpLease, after: &ActiveOpLease, event: (&str, u64),
    stored: Option<RollbackCause>, result: Option<RollbackCause>,
) -> bool {
    let prior = lease_facts(before);
    let staged = lease_facts(after);
    let exact = prior.7 is Executing && staged.7 is FencingRollback
        && (prior.0, prior.1, prior.2, prior.3, prior.4, prior.6)
            == (staged.0, staged.1, staged.2, staged.3, staged.4, staged.6)
        && staged.5 >= prior.5 && (event.0@, event.1) == (staged.0, staged.2);
    if exact {
        result == Some(match stored {
            Some(cause) => cause,
            None => RollbackCause::EffectRefused,
        })
    } else {
        result is None
    }
}

pub open spec fn pause_marker_write_result(
    expected: RollbackCause, phase: OpExecPhase, stored: Option<RollbackCause>,
) -> bool {
    phase is FencingRollback && stored == Some(expected)
}

pub open spec fn pause_marker_result(
    phase: OpExecPhase,
    lease_until_ms: i64,
    deadline_ms: i64,
    now_ms: i64,
    stored: Option<RollbackCause>,
    requested: Option<RollbackCause>,
    result: PauseMarker,
) -> bool {
    let live = now_ms < lease_until_ms;
    let executing = phase is Executing;
    match result {
        PauseMarker::Superseded => !live || executing && pending_pause_cause(requested, now_ms, deadline_ms),
        PauseMarker::InvalidCause => live && executing && requested is Some
            && !pause_cause(requested->Some_0),
        PauseMarker::CorruptCause => live && !executing
            && (stored is None || !pause_cause(stored->Some_0)),
        PauseMarker::Replay(cause) => live && !executing && stored == Some(cause) && pause_cause(cause),
        PauseMarker::Install(cause) => live && executing && requested == Some(cause)
            && pause_cause(cause) && (cause is EffectRefused || now_ms >= deadline_ms),
    }
}

} // verus!
