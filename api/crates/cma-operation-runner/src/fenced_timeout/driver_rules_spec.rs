use super::bounded_timestamp;
use super::context::{quiescence_action_is, resource_identifier};
use super::driver::{observed_authority, physical_finality};
use super::startup_rollback_rules::startup_worktree_rollback_result;
use cma_sandbox_domain::lease::lease_facts;

verus! {

pub open spec fn quiescence_key_fields_result(ctx: &OperationContext, result: QuiescenceKeyFields<'_>) -> bool {
    let lease = lease_facts(&ctx.lease);
    &&& resource_identifier(ctx, result.resource)
    &&& result.operation@ == lease.0
    &&& result.originating_fence == if lease.3 is Some { lease.3->Some_0 } else { lease.2 }
    &&& quiescence_action_is(&ctx.quiescence_target, result.action)
}

pub open spec fn quiescence_match_key_result(ctx: &OperationContext, result: Option<QuiescenceKeyFields<'_>>) -> bool {
    &&& (result is Some <==> lease_facts(&ctx.lease).7 is FencingRollback)
    &&& (result matches Some(fields) ==> quiescence_key_fields_result(ctx, fields))
}

pub open spec fn quiescence_proof_result(ctx: &OperationContext, key: Option<&str>, evidence: &QuiescenceEvidence, result: bool) -> bool {
    let lease = lease_facts(&ctx.lease);
    let authority = observed_authority(evidence);
    result <==> lease.7 is FencingRollback
        && (key matches Some(key) && authority.action_key@ == key@)
        && authority.runtime_generation == ctx.runtime_generation
        && authority.owner_member@ == lease.4
        && authority.owner_epoch == ctx.owner_epoch
        && physical_finality(ctx, evidence)
}

pub open spec fn rollback_key_request_result(ctx: &OperationContext, observation: RollbackObservation<'_>, result: Option<QuiescenceKeyFields<'_>>) -> bool {
    let lease = lease_facts(&ctx.lease);
    let scope = lease.7 is FencingRollback && (observation is Quiescence || lease.1 is StartAgent);
    &&& (result is Some <==> scope)
    &&& (result matches Some(fields) ==> resource_identifier(ctx, fields.resource) && fields.operation@ == lease.0
        && fields.originating_fence == if lease.3 is Some { lease.3->Some_0 } else { lease.2 })
    &&& (result matches Some(fields) ==> (observation is Quiescence ==> quiescence_action_is(&ctx.quiescence_target, fields.action)))
    &&& (result matches Some(fields) ==> (observation is StartupWorktree ==> fields.action == "open_agent_complete"))
}

pub open spec fn rollback_observation_result(ctx: &OperationContext, key: Option<&str>, observation: RollbackObservation<'_>, result: bool) -> bool {
    let lease = lease_facts(&ctx.lease);
    match observation {
        RollbackObservation::Quiescence(evidence) => quiescence_proof_result(ctx, key, evidence, result),
        RollbackObservation::StartupWorktree { effect_key, request_digest, detail } => match key {
            Some(key) => startup_worktree_rollback_result(lease.1, lease.7, key, effect_key, request_digest, detail, result),
            None => !result,
        },
    }
}

pub open spec fn timeout_entry_result(phase: OpExecPhase, kind: MajorOpKind, hard_deadline_ms: i64, now_ms: Option<i64>, result: TimeoutEntry) -> bool {
    let deadline = if kind is StartAgent { bounded_timestamp(hard_deadline_ms as int - 3_000) } else { hard_deadline_ms as int };
    let executing = phase is Executing;
    &&& (result == TimeoutEntry::BeginRollback(None) <==> !executing)
    &&& (result is ReadWall <==> executing && now_ms is None)
    &&& (result == TimeoutEntry::BeginRollback(Some(RollbackCause::Deadline)) <==> executing && (now_ms matches Some(now) && now as int >= deadline))
    &&& (result is BeginRollback <==> !executing || (now_ms matches Some(now) && now as int >= deadline))
    &&& (result is Poll <==> executing && (now_ms matches Some(now) && (now as int) < deadline))
    &&& (result matches TimeoutEntry::Poll { deadline_ms, remaining_ms } ==>
        deadline_ms as int == deadline && remaining_ms as int == bounded_timestamp(deadline - now_ms->Some_0 as int))
}

pub open spec fn timeout_timer_result<T>(observed: Option<T>, result: Result<T, InvalidTimerDeadline>) -> bool {
    &&& (observed matches Some(expires) ==> result == Ok(expires))
    &&& (result is Err <==> observed is None)
    &&& (result is Err ==> result == Err(InvalidTimerDeadline))
}

pub open spec fn timeout_delay_ms_result(observed: u128, result: i64) -> bool {
    &&& (observed <= i64::MAX as u128 ==> result as int == observed as int)
    &&& (observed > i64::MAX as u128 ==> result == i64::MAX)
}

pub open spec fn retry_publication_result(observed: Confirmed<()>, class: Option<&str>, result: RetryPublication<'_>) -> bool {
    &&& (result is Confirmed <==> observed is Applied || observed is Replayed)
    &&& (result matches RetryPublication::Confirmed { class: published, outcome } ==> published == class && outcome == Outcome::RetryScheduled)
    &&& (result == RetryPublication::Refused(Outcome::StaleFence) <==> observed is StaleFence)
    &&& (result == RetryPublication::Refused(Outcome::Superseded) <==> observed is Superseded)
}

pub open spec fn retry_wake_plan_result<T>(observed: Option<T>, ready_at_ms: i64, result: Option<(T, i64)>) -> bool {
    &&& (result is None <==> observed is None)
    &&& (observed matches Some(wake) ==> result == Some((wake, ready_at_ms)))
}

pub open spec fn retry_metric_class_result(class: Option<&str>, result: Option<&str>) -> bool {
    result == class
}

pub open spec fn fenced_rollback_plan_result<C>(observed: Confirmed<RollbackCause>, current: C, result: Result<(C, OpExecPhase, RollbackCause), Outcome>) -> bool {
    &&& (observed matches Confirmed::Applied(cause) ==> result == Ok((current, OpExecPhase::FencingRollback, cause)))
    &&& (observed matches Confirmed::Replayed(cause) ==> result == Ok((current, OpExecPhase::FencingRollback, cause)))
    &&& (result == Err(Outcome::StaleFence) <==> observed is StaleFence)
    &&& (result == Err(Outcome::Superseded) <==> observed is Superseded)
}

pub open spec fn rollback_publication_plan_result(ctx: &OperationContext, key: Option<&str>, observation: RollbackObservation<'_>, cause: RollbackCause, result: Result<RollbackCause, RollbackProofMismatch>) -> bool {
    &&& rollback_observation_result(ctx, key, observation, result is Ok)
    &&& (result is Ok ==> result == Ok(cause))
    &&& (result is Err ==> result == Err(RollbackProofMismatch))
}

pub open spec fn optional_timeout_refresh_result<C>(observed: Option<C>, result: TimeoutCustodyRefresh<C>) -> bool {
    &&& (result is Missing <==> observed is None)
    &&& (observed matches Some(context) ==> result == TimeoutCustodyRefresh::Current(context))
}

pub open spec fn typed_timeout_refresh_result<C>(observed: TimeoutCustodyRefresh<C>, result: Result<C, Outcome>) -> bool {
    &&& (result == Err(Outcome::Superseded) <==> observed is Missing)
    &&& (result == Err(Outcome::StaleFence) <==> observed is StaleFence)
    &&& (observed matches TimeoutCustodyRefresh::Current(context) ==> result == Ok(context))
}

}
