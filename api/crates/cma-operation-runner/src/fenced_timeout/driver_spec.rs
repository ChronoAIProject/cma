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
    match (&ctx.quiescence_target, evidence) {
        (QuiescenceTarget::Allocation { allocation_id, claim, controller },
         QuiescenceEvidence::Allocation {
            target: QuiescenceTarget::Allocation { allocation_id: got, claim: got_claim, controller: got_controller },
            late_requests_fenced, inventory_complete, surviving_pods, ..
         }) => allocation_id@.len() > 0 && allocation_id@ == got@
            && provider_object_is_final(claim, got_claim)
            && provider_object_is_final(controller, got_controller)
            && *late_requests_fenced && *inventory_complete && *surviving_pods == 0,
        (QuiescenceTarget::AgentSlot { runtime_id, boot_id, slot, authority_fence },
         QuiescenceEvidence::AgentSlot { runtime_id: rt, boot_id: boot, slot: got,
            authority_fence: fenced, surviving_processes, .. }) =>
            runtime_identity_is_final((runtime_id@, boot_id@, slot@), (rt@, boot@, got@))
            && *fenced > *authority_fence && *surviving_processes == 0,
        (QuiescenceTarget::RetainedRuntime { runtime_id, boot_id, home_identity },
         QuiescenceEvidence::RetainedRuntime { runtime_id: rt, boot_id: boot, home_identity: home,
            suspend_dispatch_closed, original_runtime_ready, .. }) =>
            runtime_identity_is_final((runtime_id@, boot_id@, home_identity@), (rt@, boot@, home@))
            && ctx.resource is Sandbox && lease_facts(&ctx.lease).1 is PauseSandbox
            && *suspend_dispatch_closed && *original_runtime_ready,
        _ => false,
    }
}

pub open spec fn quiescence_evidence_result(ctx: &OperationContext, key: &str,
    observation: &QuiescenceEvidence, published: bool) -> bool {
    let authority = observed_authority(observation);
    let lease = lease_facts(&ctx.lease);
    published <==> lease.7 is FencingRollback
        && (authority.action_key@, authority.runtime_generation, authority.owner_member@, authority.owner_epoch)
            == (key@, ctx.runtime_generation, lease.4, ctx.owner_epoch)
        && physical_finality(ctx, observation)
}

pub open spec fn stored_cause_scope(cause: RollbackCause, ctx: &OperationContext, allowed: bool) -> bool {
    allowed <==> !(cause is CreateCredentialExpiry)
        || (ctx.resource is Sandbox
            && (lease_facts(&ctx.lease).1 is ProvisionSandbox || lease_facts(&ctx.lease).1 is ClaimPreparedSandbox))
}

pub open spec fn retry_is_confirmed(observed: Confirmed<()>, emit: bool) -> bool {
    emit <==> !(observed is StaleFence || observed is Superseded)
}

pub open spec fn startup_worktree_rollback_scope_result(
    kind: MajorOpKind, phase: OpExecPhase, result: bool,
) -> bool {
    result <==> (kind is StartAgent && phase is FencingRollback)
}

pub open spec fn startup_worktree_rollback_evidence_result(
    open_key: &str, effect_key: &str, request_pin: &str, detail: &str, result: bool,
) -> bool {
    result <==> (open_key@ == effect_key@ && detail@.len() > 0
        && crate::workspace::hex_result(request_pin, false, true))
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

pub open spec fn startup_receipt_recording<T>(
    receipt: T, confirmation: Confirmed<()>, recorded: Option<T>,
) -> bool {
    &&& (recorded is Some ==> recorded == Some(receipt))
    &&& ((confirmation is Applied || confirmation is Replayed) ==> recorded is Some)
    &&& (confirmation is StaleFence ==> recorded is None)
    &&& (confirmation is Superseded ==> recorded is None)
}

pub open spec fn startup_attachment_result<T>(
    receipt: &T, scope_current: bool, outcome: Outcome, result: Option<&T>,
) -> bool {
    &&& (scope_current && outcome is Published ==> result == Some(receipt))
    &&& (result is Some ==> scope_current && outcome is Published && result == Some(receipt))
}

pub open spec fn startup_open_material_result<M, E>(
    observed: Result<Option<M>, E>, result: Result<M, StartupOpenMaterialRefusal<E>>,
) -> bool {
    match result {
        Ok(material) => observed == Ok(Some(material)),
        Err(StartupOpenMaterialRefusal::StaleFence) => observed == Ok(None),
        Err(StartupOpenMaterialRefusal::Store(error)) => observed == Err(error),
    }
}

pub open spec fn startup_open_origin_result(lease: &LeaseObservation<'_>, result: StartupOpenOrigin) -> bool {
    match result {
        StartupOpenOrigin::NotExecuting => lease.phase is FencingRollback,
        StartupOpenOrigin::Corrupt => lease.phase is Executing && (lease.origin == 0 || lease.fence < lease.origin),
        StartupOpenOrigin::Use(origin) => lease.phase is Executing && 0 < origin <= lease.fence && origin == lease.origin,
    }
}

pub open spec fn startup_store_context_result(
    context: &str, observed: &LeaseObservation<'_>, receiver_epoch: u64,
    agent: &str, claim: &LeaseObservation<'_>, claim_epoch: Option<u64>, result: bool,
) -> bool {
    let addressed = (context@, observed.id@, observed.fence, Some(receiver_epoch));
    let admitted = (agent@, claim.id@, claim.fence, claim_epoch);
    result <==> addressed == admitted
}

pub open spec fn startup_store_owner_result(
    owner: OwnerIdentity<'_>, agent: &str, claim: &LeaseObservation<'_>,
    claim_epoch: Option<u64>, result: bool,
) -> bool {
    result <==> (owner.agent_id@, owner.instance_id@, Some(owner.epoch)) == (agent@, claim.owner@, claim_epoch)
}

pub open spec fn startup_owner_write_confirmation_result<E>(
    observed: StartupOwnerWrite<E>, result: Result<Confirmed<()>, E>,
) -> bool {
    &&& (result == Ok(Confirmed::Applied(())) <==>
        observed == (StartupOwnerWrite::Written { authority_current: true }))
    &&& (result == Ok(Confirmed::Superseded) <==>
        (observed is Conflict || observed == (StartupOwnerWrite::Written { authority_current: false })))
    &&& (observed matches StartupOwnerWrite::Failed(error) ==> result == Err(error))
}

pub open spec fn startup_write_witness_result<W>(
    confirmation: Confirmed<()>, witness: W, result: ((Confirmed<()>, Option<W>), bool),
) -> bool {
    &&& result.0.0 == confirmation
    &&& (result.1 <==> confirmation is Applied)
    &&& (result.0.1 is Some <==> result.1)
    &&& (result.0.1 is Some ==> result.0.1 == Some(witness))
}

pub open spec fn startup_open_pin_fields_result<B, S>(
    payload: Option<B>, provenance: Option<B>, resolved_skills: Option<S>, result: StartupOpenPinFields<B>,
) -> bool {
    match result {
        StartupOpenPinFields::Initial => payload is None && provenance is None && resolved_skills is None,
        StartupOpenPinFields::Pinned { payload: stored_payload, provenance: stored_provenance } =>
            payload == Some(stored_payload) && provenance == Some(stored_provenance),
        StartupOpenPinFields::Corrupt =>
            (payload is Some) != (provenance is Some)
                || (payload is None && provenance is None && resolved_skills is Some),
    }
}

pub open spec fn startup_write_completion_result<T, W, E>(
    attempt: StartupTransactionOutcome<(Confirmed<T>, Option<W>), E>,
    result: StartupWriteCompletion<T, W, E>,
) -> bool {
    match result {
        StartupWriteCompletion::Confirmed(confirmed) =>
            attempt matches StartupTransactionOutcome::Settled((saved, _)) && confirmed == saved,
        StartupWriteCompletion::Readback(witness) =>
            attempt matches StartupTransactionOutcome::Unknown((_, Some(saved)), _) && witness == saved,
        StartupWriteCompletion::DriverError(error) =>
            (attempt matches StartupTransactionOutcome::Exhausted(saved) && error == saved)
                || (attempt matches StartupTransactionOutcome::Unknown((_, None), saved) && error == saved),
        StartupWriteCompletion::Deadline => attempt is Deadline,
    }
}

pub open spec fn startup_read_completion_result<T, E>(
    attempt: StartupTransactionOutcome<T, E>, result: StartupReadCompletion<T, E>,
) -> bool {
    match result {
        StartupReadCompletion::Settled(value) =>
            attempt matches StartupTransactionOutcome::Settled(saved) && value == saved,
        StartupReadCompletion::DriverError(error) =>
            (attempt matches StartupTransactionOutcome::Unknown(_, saved) && error == saved)
                || (attempt matches StartupTransactionOutcome::Exhausted(saved) && error == saved),
        StartupReadCompletion::Deadline => attempt is Deadline,
    }
}

pub open spec fn startup_rollback_lease_in_scope_result<L>(
    lease: L, scope_current: bool, result: Option<L>,
) -> bool {
    &&& (result is Some <==> scope_current)
    &&& (result is Some ==> result == Some(lease))
}

pub open spec fn startup_confirm_rollback_cause_result(
    observed: Confirmed<()>, cause: RollbackCause, result: Confirmed<RollbackCause>,
) -> bool {
    match result {
        Confirmed::Applied(actual) => observed is Applied && actual == cause,
        Confirmed::Replayed(actual) => observed is Replayed && actual == cause,
        Confirmed::StaleFence => observed is StaleFence,
        Confirmed::Superseded => observed is Superseded,
    }
}

pub open spec fn startup_deadline_guard_result(
    timing: StartupLeaseTiming, result: Option<StartupDeadlineGuard>,
) -> bool {
    &&& ((result == Some(StartupDeadlineGuard::BeforeDeadline)) <==> timing is Executing)
    &&& ((result == Some(StartupDeadlineGuard::AtOrAfter { headroom_ms: START_AGENT_ROLLBACK_HEADROOM_MS }))
        <==> timing is ExecutionExpired)
    &&& (result is None <==> timing is RollingBack)
}

pub open spec fn startup_rollback_admission_result(
    requested: Option<RollbackCause>, result: StartupRollbackAdmission,
) -> bool {
    match result {
        StartupRollbackAdmission::Superseded => requested is None,
        StartupRollbackAdmission::Conflict => requested == Some(RollbackCause::CreateCredentialExpiry),
        StartupRollbackAdmission::Write { cause, timing, retain_failure_evidence } => {
            &&& requested == Some(cause)
            &&& (cause is Deadline || cause is EffectRefused)
            &&& (timing is ExecutionExpired <==> cause is Deadline)
            &&& (timing is Executing <==> cause is EffectRefused)
            &&& (retain_failure_evidence <==> cause is EffectRefused)
        }
    }
}

pub open spec fn startup_lease_phase_result(timing: StartupLeaseTiming, result: OpExecPhase) -> bool {
    (result is FencingRollback <==> timing is RollingBack)
        && (result is Executing <==> !(timing is RollingBack))
}

pub open spec fn startup_rollback_failure_evidence_result<W, S>(
    worktree: Option<W>, skill: Option<S>, result: StartupRollbackFailureEvidence<W, S>,
) -> bool {
    match result {
        StartupRollbackFailureEvidence::Worktree(refusal) => worktree == Some(refusal),
        StartupRollbackFailureEvidence::Skill(failure) => worktree is None && skill == Some(failure),
        StartupRollbackFailureEvidence::None => worktree is None && skill is None,
    }
}

pub open spec fn startup_rollback_custody_refusal_result(
    observed: Confirmed<()>, result: Option<Confirmed<RollbackCause>>,
) -> bool {
    match result {
        None => observed is Applied || observed is Replayed,
        Some(Confirmed::StaleFence) => observed is StaleFence,
        Some(Confirmed::Superseded) => observed is Superseded,
        Some(Confirmed::Applied(_)) | Some(Confirmed::Replayed(_)) => false,
    }
}

pub open spec fn startup_fence_allows_effect_result(observed: Confirmed<()>, result: bool) -> bool {
    result <==> observed is Applied
}

pub open spec fn startup_retained_rollback_result(
    previous: RollbackCause, scope_current: bool, result: (Confirmed<RollbackCause>, bool),
) -> bool {
    &&& (result.1 <==> scope_current)
    &&& (result.1 ==> result.0 == Confirmed::Applied(previous))
    &&& (!result.1 ==> result.0 is Superseded)
}

pub open spec fn startup_retry_within_deadline_result(
    ready_at_ms: i64, deadline_ms: i64, result: bool,
) -> bool {
    result <==> ready_at_ms <= deadline_ms
}

pub open spec fn startup_retry_admission_result(
    hold: Option<i64>, ready_at_ms: i64, result: StartupRetryAdmission,
) -> bool {
    &&& (hold matches Some(wake) ==> result == StartupRetryAdmission::Hold(wake))
    &&& (hold is None ==> result == StartupRetryAdmission::Schedule(ready_at_ms))
}

pub open spec fn startup_retry_attempt_result(attempt: u32, plan: StartupRetryAttempt) -> bool {
    &&& plan.current as int == attempt as int
    &&& plan.increment == 1
    &&& plan.next as int - plan.current as int == plan.increment as int
}

pub open spec fn outcome_custody_refusal(outcome: Outcome, refused: bool) -> bool {
    refused <==> outcome is StaleFence || outcome is Superseded
}

pub open spec fn startup_attempt_completion_result<S>(
    stopped: Option<S>, outcome: Outcome, result: StartupAttemptCompletion<S>,
) -> bool {
    &&& (stopped is None ==> result == StartupAttemptCompletion::Finish(outcome))
    &&& (stopped matches Some(recorded) ==> result == StartupAttemptCompletion::Stopped(recorded))
}

pub open spec fn startup_ready_confirmation_result(
    action: StartupReadyAction, result: Result<Confirmed<()>, StartupReadyRefusal>,
) -> bool {
    &&& (action is ActivateThenNotify ==> result == Ok(Confirmed::Applied(())))
    &&& (action is Activate ==> result == Ok(Confirmed::Replayed(())))
    &&& (action is StaleFence ==> result == Ok(Confirmed::StaleFence))
    &&& (action is Superseded ==> result == Ok(Confirmed::Superseded))
    &&& (action is ReportAborted ==> result == Err(StartupReadyRefusal::Aborted))
    &&& (action is ReportUnresolved ==> result == Err(StartupReadyRefusal::Unresolved))
}

pub open spec fn startup_readback_confirmation_result<T, E>(
    commit: CommitResolution<E>, scope_current: bool, receipt: T, result: Option<Confirmed<T>>,
) -> bool {
    match result {
        Some(Confirmed::Replayed(observed)) => commit is Committed && scope_current && observed == receipt,
        Some(Confirmed::Superseded) => commit is Committed && !scope_current,
        None => !(commit is Committed),
        Some(Confirmed::Applied(_)) | Some(Confirmed::StaleFence) => false,
    }
}

pub open spec fn startup_snapshot_action_result<E>(
    observation: Result<Confirmed<()>, E>, action: StartupSnapshotAction<E>,
) -> bool {
    &&& (action is ConfirmReplay <==> observation matches Ok(Confirmed::Replayed(_)))
    &&& (action matches StartupSnapshotAction::Abort(retained) ==> observation == retained)
}

pub open spec fn startup_open_pin_result<E>(
    written: Result<Confirmed<()>, E>, result: Result<(), StartupOpenPinRefusal<E>>,
) -> bool {
    let durable = (written matches Ok(Confirmed::Applied(_))) || (written matches Ok(Confirmed::Replayed(_)));
    &&& (result is Ok <==> durable)
    &&& (written matches Ok(Confirmed::StaleFence) ==> result matches Err(StartupOpenPinRefusal::StaleFence))
    &&& (written matches Ok(Confirmed::Superseded) ==> result matches Err(StartupOpenPinRefusal::Superseded))
    &&& (written matches Err(error) ==> result matches Err(StartupOpenPinRefusal::Store(original)) && error == original)
}

pub open spec fn startup_notice_action_result(confirmation: Confirmed<()>, action: StartupNoticeAction) -> bool {
    &&& ((confirmation is Applied || confirmation is Replayed) ==> action is WaitForOpen)
    &&& (confirmation is StaleFence ==> action is StaleFence)
    &&& (confirmation is Superseded ==> action is Superseded)
}

pub open spec fn startup_agent_slot_result(
    target: &QuiescenceTarget, result: Option<StartupAgentSlot<'_>>,
) -> bool {
    &&& (result is Some <==> target is AgentSlot)
    &&& (target matches QuiescenceTarget::AgentSlot { runtime_id, boot_id, slot, authority_fence }
        ==> result matches Some(pinned) && pinned.runtime_id@ == runtime_id@
            && pinned.boot_id@ == boot_id@ && pinned.slot@ == slot@
            && pinned.authority_fence == *authority_fence)
}

pub open spec fn startup_purge_reservation_result<Plan>(
    plan: Option<Plan>, scope_current: bool, result: StartupPurgeReservation<Plan>,
) -> bool {
    &&& (result is Superseded <==> !scope_current)
    &&& (result is Wait <==> scope_current && plan is None)
    &&& (result is Use <==> scope_current && plan is Some)
    &&& (result matches StartupPurgeReservation::Use(reserved) ==> plan == Some(reserved))
}

pub open spec fn startup_purge_custody_result<C>(
    custody: &Option<C>, scope_current: Option<bool>, result: StartupPurgeCustody,
) -> bool {
    &&& (result is StaleFence <==> custody is None)
    &&& (result is ReadScope <==> custody is Some && scope_current is None)
    &&& (result is Superseded <==> custody is Some && scope_current == Some(false))
    &&& (result is Send <==> custody is Some && scope_current == Some(true))
}

pub open spec fn startup_purge_action_result<P>(observed: Option<Confirmed<P>>, action: StartupPurgeAction<P>) -> bool {
    &&& (observed is None ==> action is WaitForProof)
    &&& (observed matches Some(Confirmed::Applied(proof)) ==> action matches StartupPurgeAction::UseProof(original) && original == proof)
    &&& (observed matches Some(Confirmed::Replayed(proof)) ==> action matches StartupPurgeAction::UseProof(original) && original == proof)
    &&& (observed matches Some(Confirmed::StaleFence) ==> action is StaleFence)
    &&& (observed matches Some(Confirmed::Superseded) ==> action is Superseded)
}

pub open spec fn retry_wake_result(ready_at: i64, now: i64, result: u64) -> bool {
    let distance = ready_at as int - now as int;
    &&& (distance <= 0 ==> result == 0)
    &&& (0 < distance <= i64::MAX as int ==> result as int == distance)
    &&& (distance > i64::MAX as int ==> result as int == i64::MAX as int)
}

}
