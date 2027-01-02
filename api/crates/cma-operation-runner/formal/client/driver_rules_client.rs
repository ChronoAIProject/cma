use cma_operation_runner::fenced_timeout::{
    driver_rules::*, Confirmed, OperationContext, OperationResource, Outcome, QuiescenceEvidence,
    QuiescenceTarget, RollbackCause,
};
use cma_sandbox_domain::lease::{lease_facts, MajorOpKind, OpExecPhase};
use vstd::prelude::*;

verus! {

pub fn check_quiescence_key_fields(ctx: &OperationContext) {
    let fields = quiescence_key_fields(ctx);
    let ghost lease = lease_facts(&ctx.lease);
    let ghost registered = fields.operation@ == lease.0
        && fields.originating_fence == if lease.3 is Some { lease.3->Some_0 } else { lease.2 }
        && (match &ctx.resource {
            OperationResource::Sandbox => fields.resource@ == ctx.sandbox_id.0@,
            OperationResource::Agent(id) | OperationResource::Workspace(id) => fields.resource@ == id@,
        })
        && (ctx.quiescence_target is Allocation ==> fields.action == "rollback.fence_allocation")
        && (ctx.quiescence_target is AgentSlot ==> fields.action == "rollback.fence_agent_slot")
        && (ctx.quiescence_target is RetainedRuntime ==> fields.action == "rollback.fence_runtime_transition");
    assert(registered); // checks quiescence_key_fields_result with driver_rules_client::check_quiescence_key_fields in fenced_timeout::driver::rollback_proof_requires_the_original_context_key
}

pub fn check_quiescence_match_key(ctx: &OperationContext) {
    let selected = quiescence_match_key(ctx);
    let ghost lease = lease_facts(&ctx.lease);
    let ghost registered = (selected is Some <==> lease.7 is FencingRollback)
        && (selected matches Some(fields) ==> fields.operation@ == lease.0
            && fields.originating_fence == if lease.3 is Some { lease.3->Some_0 } else { lease.2 })
        && (selected matches Some(fields) ==> (ctx.quiescence_target is AgentSlot ==> fields.action == "rollback.fence_agent_slot"));
    assert(registered); // checks quiescence_match_key_result with driver_rules_client::check_quiescence_match_key in fenced_timeout::driver::rollback_proof_requires_the_original_context_key
}

pub fn check_quiescence_proof(ctx: &OperationContext, key: &str, evidence: &QuiescenceEvidence) {
    let accepted = quiescence_proof_matches(ctx, Some(key), evidence);
    let absent = quiescence_proof_matches(ctx, None, evidence);
    let ghost authority = match evidence {
        QuiescenceEvidence::Allocation { authority, .. }
        | QuiescenceEvidence::AgentSlot { authority, .. }
        | QuiescenceEvidence::RetainedRuntime { authority, .. } => authority,
    };
    let ghost lease = lease_facts(&ctx.lease);
    let ghost exact_authority = lease.7 is FencingRollback && authority.action_key@ == key@
        && authority.owner_member@ == lease.4 && authority.owner_epoch == ctx.owner_epoch
        && authority.runtime_generation == ctx.runtime_generation;
    let ghost allocation = match (&ctx.quiescence_target, evidence) {
        (QuiescenceTarget::Allocation { allocation_id, claim: None, controller: None },
         QuiescenceEvidence::Allocation {
            target: QuiescenceTarget::Allocation { allocation_id: observed, claim: None, controller: None },
            late_requests_fenced, inventory_complete, surviving_pods, ..
         }) => Some(allocation_id@.len() > 0 && allocation_id@ == observed@
           && *late_requests_fenced && *inventory_complete && *surviving_pods == 0),
        _ => None,
    };
    let ghost registered = !absent && (accepted ==> exact_authority)
        && (allocation matches Some(finality) ==> (accepted <==> exact_authority && finality));
    assert(registered); // checks quiescence_proof_result with driver_rules_client::check_quiescence_proof in fenced_timeout::driver::rollback_proof_requires_the_original_context_key
}

pub fn check_timeout_entry(phase: OpExecPhase, kind: MajorOpKind, deadline: i64, now: Option<i64>) {
    let entry = timeout_entry(phase, kind, deadline, now);
    let rollback = timeout_entry(OpExecPhase::FencingRollback, MajorOpKind::StartAgent, 5000, Some(9000));
    let sample = timeout_entry(OpExecPhase::Executing, MajorOpKind::PauseSandbox, 3000, None);
    let equal = timeout_entry(OpExecPhase::Executing, MajorOpKind::StartAgent, 5000, Some(2000));
    let before = timeout_entry(OpExecPhase::Executing, MajorOpKind::StartAgent, 5000, Some(1999));
    let normal = timeout_entry(OpExecPhase::Executing, MajorOpKind::PauseSandbox, 5000, Some(4999));
    let capped = timeout_entry(OpExecPhase::Executing, MajorOpKind::PauseSandbox, i64::MAX, Some(i64::MIN));
    let ghost registered = rollback == TimeoutEntry::BeginRollback(None) && sample is ReadWall && equal == TimeoutEntry::BeginRollback(Some(RollbackCause::Deadline))
        && before == (TimeoutEntry::Poll { deadline_ms: 2000, remaining_ms: 1 })
        && normal == (TimeoutEntry::Poll { deadline_ms: 5000, remaining_ms: 1 })
        && capped == (TimeoutEntry::Poll { deadline_ms: i64::MAX, remaining_ms: i64::MAX as u64 })
        && (entry == TimeoutEntry::BeginRollback(None) <==> phase is FencingRollback)
        && (entry is ReadWall <==> phase is Executing && now is None);
    assert(registered); // checks timeout_entry_result with driver_rules_client::check_timeout_entry in fenced_timeout::driver::timeout_entry_keeps_phase_and_deadline_precedence
}

pub fn check_timeout_timer<T>(observed: Option<T>) {
    let timer = timeout_timer(observed);
    let expired = timeout_timer::<u64>(None);
    let ready = timeout_timer(Some(17u64));
    let ghost registered = expired == Err(InvalidTimerDeadline) && ready == Ok(17u64)
        && (timer is Err <==> observed is None) && (observed is Some ==> timer == Ok(observed->Some_0));
    assert(registered); // checks timeout_timer_result with driver_rules_client::check_timeout_timer in fenced_timeout::driver::timeout_entry_keeps_phase_and_deadline_precedence
}

pub fn check_timeout_delay_ms(observed: u128) {
    let delay = timeout_delay_ms(observed);
    let ordinary = timeout_delay_ms(37);
    let capped = timeout_delay_ms(i64::MAX as u128 + 1);
    let ghost registered = ordinary == 37 && capped == i64::MAX
        && (observed <= i64::MAX as u128 ==> delay as int == observed as int)
        && (observed > i64::MAX as u128 ==> delay == i64::MAX);
    assert(registered); // checks timeout_delay_ms_result with driver_rules_client::check_timeout_delay_ms in fenced_timeout::driver::timeout_entry_keeps_phase_and_deadline_precedence
}

pub fn check_retry_publication(observed: Confirmed<()>, class: Option<&str>) {
    let selected = retry_publication(observed, class);
    let applied = retry_publication(Confirmed::Applied(()), Some("pending"));
    let replayed = retry_publication(Confirmed::Replayed(()), None);
    let stale = retry_publication(Confirmed::StaleFence, Some("pending"));
    let moved = retry_publication(Confirmed::Superseded, Some("pending"));
    let ghost registered = applied == (RetryPublication::Confirmed { class: Some("pending"), outcome: Outcome::RetryScheduled })
        && replayed == (RetryPublication::Confirmed { class: None, outcome: Outcome::RetryScheduled })
        && stale == RetryPublication::Refused(Outcome::StaleFence)
        && moved == RetryPublication::Refused(Outcome::Superseded)
        && (selected is Confirmed <==> observed is Applied || observed is Replayed)
        && (selected matches RetryPublication::Confirmed { class: recorded, outcome } ==> recorded == class && outcome == Outcome::RetryScheduled);
    assert(registered); // checks retry_publication_result with driver_rules_client::check_retry_publication in fenced_timeout::driver::retry_driver_wakes_only_after_confirmed_store_write
}

pub fn check_retry_wake_plan<T>(observed: Option<T>, ready: i64) {
    let selected = retry_wake_plan(observed, ready);
    let wake = retry_wake_plan(Some(23u64), 41);
    let absent = retry_wake_plan::<u64>(None, 41);
    let ghost registered = wake == Some((23u64, 41i64)) && absent is None
        && (selected is None <==> observed is None)
        && (observed is Some ==> selected == Some((observed->Some_0, ready)));
    assert(registered); // checks retry_wake_plan_result with driver_rules_client::check_retry_wake_plan in fenced_timeout::driver::retry_driver_wakes_only_after_confirmed_store_write
}

pub fn check_retry_metric_class(class: Option<&str>) {
    let selected = retry_metric_class(class);
    let label = retry_metric_class(Some("pending"));
    let absent = retry_metric_class(None);
    assert(selected == class && label == Some("pending") && absent is None); // checks retry_metric_class_result with driver_rules_client::check_retry_metric_class in fenced_timeout::driver::native_retry_counts_only_a_classified_retry
}

pub fn check_fenced_rollback_plan<C>(observed: Confirmed<RollbackCause>, current: C) {
    let selected = fenced_rollback_plan(observed, current);
    let replay = fenced_rollback_plan(Confirmed::Replayed(RollbackCause::EffectRefused), 81u64);
    let stale = fenced_rollback_plan(Confirmed::StaleFence, 81u64);
    let ghost registered = replay == Ok((81u64, OpExecPhase::FencingRollback, RollbackCause::EffectRefused))
        && stale == Err(Outcome::StaleFence)
        && (observed matches Confirmed::Applied(cause) ==> selected == Ok((current, OpExecPhase::FencingRollback, cause)))
        && (observed matches Confirmed::Replayed(cause) ==> selected == Ok((current, OpExecPhase::FencingRollback, cause)))
        && (selected == Err(Outcome::Superseded) <==> observed is Superseded);
    assert(registered); // checks fenced_rollback_plan_result with driver_rules_client::check_fenced_rollback_plan in fenced_timeout::driver::rollback_driver_awaits_fence_then_quiescence_then_readback_then_publication
}

pub fn check_rollback_key_request(ctx: &OperationContext, evidence: &QuiescenceEvidence) {
    let quiescence = rollback_key_request(ctx, RollbackObservation::Quiescence(evidence));
    let worktree = rollback_key_request(ctx, RollbackObservation::StartupWorktree { effect_key: "open", request_digest: &[], detail: "checkout" });
    let ghost lease = lease_facts(&ctx.lease);
    let ghost registered = (quiescence is Some <==> lease.7 is FencingRollback)
        && (quiescence matches Some(fields) ==> (ctx.quiescence_target is RetainedRuntime ==> fields.action == "rollback.fence_runtime_transition"))
        && (worktree is Some <==> lease.1 is StartAgent && lease.7 is FencingRollback)
        && (worktree matches Some(fields) ==> fields.action == "open_agent_complete" && fields.operation@ == lease.0
            && fields.originating_fence == if lease.3 is Some { lease.3->Some_0 } else { lease.2 });
    assert(registered); // checks rollback_key_request_result with driver_rules_client::check_rollback_key_request in fenced_timeout::driver::rollback_driver_uses_typed_startup_checkout_evidence
}

pub fn check_rollback_observation(ctx: &OperationContext) {
    let digest = &[b'a'; 64];
    let observed = RollbackObservation::StartupWorktree { effect_key: "open", request_digest: digest, detail: "checkout" };
    let accepted = rollback_observation_matches(ctx, Some("open"), observed);
    let refused = rollback_observation_matches(ctx, Some("other"), observed);
    let absent = rollback_observation_matches(ctx, None, observed);
    proof { reveal_strlit("checkout"); reveal_strlit("open"); reveal_strlit("other"); }
    let ghost lease = lease_facts(&ctx.lease);
    assert(!refused && !absent && (accepted <==> lease.1 is StartAgent && lease.7 is FencingRollback)); // checks rollback_observation_result with driver_rules_client::check_rollback_observation in fenced_timeout::driver::rollback_driver_uses_typed_startup_checkout_evidence
}

pub fn check_rollback_publication_plan(ctx: &OperationContext) {
    let digest = &[b'a'; 64];
    let observed = RollbackObservation::StartupWorktree { effect_key: "open", request_digest: digest, detail: "checkout" };
    let accepted = rollback_publication_plan(ctx, Some("open"), observed, RollbackCause::EffectRefused);
    let refused = rollback_publication_plan(ctx, None, observed, RollbackCause::Deadline);
    proof { reveal_strlit("checkout"); }
    let ghost lease = lease_facts(&ctx.lease);
    let ghost registered = refused == Err(RollbackProofMismatch)
        && (accepted == Ok(RollbackCause::EffectRefused) <==> lease.1 is StartAgent && lease.7 is FencingRollback);
    assert(registered); // checks rollback_publication_plan_result with driver_rules_client::check_rollback_publication_plan in fenced_timeout::driver::rollback_driver_uses_typed_startup_checkout_evidence
}

pub fn check_optional_timeout_refresh<C>(observed: Option<C>) {
    let result = optional_timeout_refresh(observed);
    let missing = optional_timeout_refresh::<u64>(None);
    let present = optional_timeout_refresh(Some(71u64));
    let ghost exact = missing is Missing && present == TimeoutCustodyRefresh::Current(71u64)
        && (result is Missing <==> observed is None)
        && (observed is Some ==> result == TimeoutCustodyRefresh::Current(observed->Some_0));
    assert(exact); // checks optional_timeout_refresh_result with driver_rules_client::check_optional_timeout_refresh in fenced_timeout::driver::rollback_driver_stops_before_publication_without_current_proof
}

pub fn check_typed_timeout_refresh<C>(observed: TimeoutCustodyRefresh<C>) {
    let ghost input = observed;
    let result = typed_timeout_refresh(observed);
    let stale = typed_timeout_refresh::<u64>(TimeoutCustodyRefresh::StaleFence);
    let missing = typed_timeout_refresh::<u64>(TimeoutCustodyRefresh::Missing);
    let live = typed_timeout_refresh(TimeoutCustodyRefresh::Current(71u64));
    let ghost exact = stale == Err(Outcome::StaleFence) && missing == Err(Outcome::Superseded) && live == Ok(71u64)
        && (result == Err(Outcome::Superseded) <==> input is Missing)
        && (result == Err(Outcome::StaleFence) <==> input is StaleFence)
        && (input matches TimeoutCustodyRefresh::Current(context) ==> result == Ok(context));
    assert(exact); // checks typed_timeout_refresh_result with driver_rules_client::check_typed_timeout_refresh in fenced_timeout::driver::typed_stale_custody_stops_guard_at_each_refresh
}

}
