use super::context::stored_object_frame;
use cma_sandbox_domain::lease::lease_facts;

verus! {

pub open spec fn observed_authority(evidence: &QuiescenceEvidence) -> &QuiescenceAuthority {
    match evidence {
        QuiescenceEvidence::Allocation { authority, .. }
        | QuiescenceEvidence::AgentSlot { authority, .. }
        | QuiescenceEvidence::RetainedRuntime { authority, .. } => authority,
    }
}

pub open spec fn provider_object_is_final(wanted: &Option<super::ProviderObjectVersion>,
    got: &Option<super::ProviderObjectVersion>) -> bool {
    let actual = stored_object_frame(got);
    actual == stored_object_frame(wanted)
        && (actual matches Some((uid, version)) ==> uid.len() > 0 && version.len() > 0)
}

pub open spec fn runtime_identity_is_final(wanted: (Seq<char>, Seq<char>, Seq<char>),
    got: (Seq<char>, Seq<char>, Seq<char>)) -> bool {
    wanted == got && got.0.len() > 0 && got.1.len() > 0 && got.2.len() > 0
}

pub open spec fn physical_finality(ctx: &OperationContext, evidence: &QuiescenceEvidence) -> bool {
    let allocation = (&ctx.quiescence_target, evidence) matches
        (QuiescenceTarget::Allocation { allocation_id, claim, controller },
         QuiescenceEvidence::Allocation {
            target: QuiescenceTarget::Allocation { allocation_id: got, claim: got_claim, controller: got_controller },
            late_requests_fenced, inventory_complete, surviving_pods, ..
         }) && allocation_id@.len() > 0 && allocation_id@ == got@
            && provider_object_is_final(claim, got_claim)
            && provider_object_is_final(controller, got_controller)
            && *late_requests_fenced && *inventory_complete && *surviving_pods == 0;
    let slot = (&ctx.quiescence_target, evidence) matches
        (QuiescenceTarget::AgentSlot { runtime_id, boot_id, slot, authority_fence },
         QuiescenceEvidence::AgentSlot { runtime_id: rt, boot_id: boot, slot: got,
            authority_fence: fenced, surviving_processes, .. }) &&
            runtime_identity_is_final((runtime_id@, boot_id@, slot@), (rt@, boot@, got@))
            && *fenced > *authority_fence && *surviving_processes == 0;
    let retained = (&ctx.quiescence_target, evidence) matches
        (QuiescenceTarget::RetainedRuntime { runtime_id, boot_id, home_identity },
         QuiescenceEvidence::RetainedRuntime { runtime_id: rt, boot_id: boot, home_identity: home,
            suspend_dispatch_closed, original_runtime_ready, .. }) &&
            runtime_identity_is_final((runtime_id@, boot_id@, home_identity@), (rt@, boot@, home@))
            && ctx.resource is Sandbox && lease_facts(&ctx.lease).1 is PauseSandbox
            && *suspend_dispatch_closed && *original_runtime_ready;
    allocation || slot || retained
}

pub open spec fn quiescence_evidence_is_exact(ctx: &OperationContext, key: &str,
    observation: &QuiescenceEvidence) -> bool {
    let authority = observed_authority(observation);
    let lease = lease_facts(&ctx.lease);
    lease.7 is FencingRollback
        && (authority.action_key@, authority.runtime_generation, authority.owner_member@, authority.owner_epoch)
            == (key@, ctx.runtime_generation, lease.4, ctx.owner_epoch)
        && physical_finality(ctx, observation)
}

pub open spec fn quiescence_evidence_result(ctx: &OperationContext, key: &str,
    observation: &QuiescenceEvidence, published: bool) -> bool {
    published <==> quiescence_evidence_is_exact(ctx, key, observation)
}

pub open spec fn stored_cause_allowed(cause: RollbackCause, ctx: &OperationContext) -> bool {
    !(cause is CreateCredentialExpiry)
        || (ctx.resource is Sandbox
            && (lease_facts(&ctx.lease).1 is ProvisionSandbox || lease_facts(&ctx.lease).1 is ClaimPreparedSandbox))
}

pub open spec fn stored_cause_scope(cause: RollbackCause, ctx: &OperationContext, allowed: bool) -> bool {
    allowed <==> stored_cause_allowed(cause, ctx)
}

pub open spec fn pause_cancellation_authority_result(
    ctx: &OperationContext, cause: RollbackCause, key: &str,
    evidence: &QuiescenceEvidence, accepted: bool,
) -> bool {
    accepted <==> lease_facts(&ctx.lease).1 is PauseSandbox
        && stored_cause_allowed(cause, ctx)
        && quiescence_evidence_is_exact(ctx, key, evidence)
}

pub open spec fn retry_is_confirmed(observed: Confirmed<()>, emit: bool) -> bool {
    emit <==> !(observed is StaleFence || observed is Superseded)
}

pub open spec fn rollback_fence_cause_result(
    observed: Confirmed<RollbackCause>, result: Result<RollbackCause, Outcome>,
) -> bool {
    &&& (result is Ok <==> observed is Applied || observed is Replayed)
    &&& (observed matches Confirmed::Applied(cause) ==> result == Ok(cause))
    &&& (observed matches Confirmed::Replayed(cause) ==> result == Ok(cause))
    &&& (result == Err(Outcome::StaleFence) <==> observed is StaleFence)
    &&& (result == Err(Outcome::Superseded) <==> observed is Superseded)
}

pub open spec fn refreshed_timeout_custody_result<C>(
    observed: Option<C>, result: Result<C, Outcome>,
) -> bool {
    &&& (result == Err(Outcome::Superseded) <==> observed is None)
    &&& (result is Ok <==> observed is Some)
    &&& (observed is Some ==> result == Ok(observed->Some_0))
}

pub open spec fn rollback_finality_read_result<P>(
    observed: Option<P>, result: Result<P, Outcome>,
) -> bool {
    &&& (result == Err(Outcome::AwaitingQuiescence) <==> observed is None)
    &&& (result is Ok <==> observed is Some)
    &&& (observed is Some ==> result == Ok(observed->Some_0))
}

pub open spec fn confirmed_outcome(observed: Confirmed<()>, success: Outcome, result: Outcome) -> bool {
    &&& (observed is StaleFence ==> result == Outcome::StaleFence)
    &&& (observed is Superseded ==> result == Outcome::Superseded)
    &&& (!(observed is StaleFence || observed is Superseded) ==> result == success)
}

pub open spec fn retry_wake_result(ready_at: i64, now: i64, result: u64) -> bool {
    let distance = ready_at as int - now as int;
    &&& (distance <= 0 ==> result == 0)
    &&& (0 < distance <= i64::MAX as int ==> result as int == distance)
    &&& (distance > i64::MAX as int ==> result as int == i64::MAX as int)
}

}
