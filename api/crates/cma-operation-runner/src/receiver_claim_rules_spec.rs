use cma_sandbox_domain::placement::observed_scope_result;

verus! {

pub open spec fn candidate_admitted_result(scope: &WorkScope<'_>, id: &str, sandbox: &str, revision: u64,
    shard: u16, canonical: u16, result: bool) -> bool {
    &&& (id@ == sandbox@ ==> observed_scope_result(scope, revision, shard, canonical, result))
    &&& (id@ != sandbox@ ==> !result)
}

pub open spec fn incumbent_claimable_result(expected: Option<&str>, operation: &str, kind: MajorOpKind,
    supported: bool, result: bool) -> bool {
    result <==> supported && !(kind is RetireSandbox) && (expected is None || expected->Some_0@ == operation@)
}

pub open spec fn confirmed_value_result<T>(observed: Confirmed<T>, result: Option<T>) -> bool {
    match observed {
        Confirmed::Applied(value) => result == Some(value),
        Confirmed::Replayed(value) => result == Some(value),
        Confirmed::StaleFence => result is None,
        Confirmed::Superseded => result is None,
    }
}

pub open spec fn renewed_claim_result<T>(renewal: LeaseRenewal<T>, incumbent: T, result: Option<HeldClaim<T>>) -> bool {
    match renewal {
        LeaseRenewal::Renewed(claim) => result is Some && result->Some_0.claim == claim && result->Some_0.renewed,
        LeaseRenewal::AtDeadline => result is Some && result->Some_0.claim == incumbent && !result->Some_0.renewed,
        LeaseRenewal::Mismatch => result is None,
    }
}

pub open spec fn stopped_source_result<P, Delay, Wake>(observed: Result<P, PhaseBError<Delay, Wake>>,
    result: StoppedSource<P>) -> bool {
    match observed {
        Ok(proof) => result == StoppedSource::Observed(proof),
        Err(PhaseBError::CustodyLost) => result is Yield,
        Err(PhaseBError::RetryAfter(_)) => result is Yield,
        Err(PhaseBError::RetryNativeHomeAt { .. }) => result is Yield,
        Err(PhaseBError::RetainedRuntimeUnverified) => result is RuntimeUnverified,
        Err(PhaseBError::Fatal) => result is Unqualified,
        Err(PhaseBError::CreateCredentialExpiry) => result is Unqualified,
    }
}

pub open spec fn unpublished_target_read_result(replayed: bool, result: bool) -> bool {
    result <==> !replayed
}

pub open spec fn stopped_source_window_result<T>(until: Option<T>, unpublished: bool, result: Option<T>) -> bool {
    &&& (unpublished ==> result is None)
    &&& (!unpublished ==> result == until)
}

pub open spec fn candidate_still_placed_result(current: Option<&WorkScope<'_>>, scanned: u64, revision: u64,
    shard: u16, canonical: u16, result: bool) -> bool {
    match current {
        Some(scope) => {
            &&& (scope.placement_revision == scanned ==> observed_scope_result(scope, revision, shard, canonical, result))
            &&& (scope.placement_revision != scanned ==> !result)
        },
        None => !result,
    }
}

pub open spec fn claim_reread_result(renewed: bool, placement_extension_ns: u128, result: bool) -> bool {
    result <==> renewed || placement_extension_ns > 0
}

pub open spec fn entry_witness_result(kind: MajorOpKind, phase: OpExecPhase, bound: bool,
    result: Option<&'static str>) -> bool {
    &&& (result is None <==> phase is FencingRollback || (bound && !(kind is PauseSandbox)))
    &&& (result is Some && bound ==> result->Some_0@ == "custody_confirmed"@)
    &&& (result is Some && !bound ==> result->Some_0@ == "undispatched_create_confirmed"@)
}

pub open spec fn placement_end_result(holds_shard: Option<bool>, result: &'static str) -> bool {
    match holds_shard {
        None => result@ == "placement expired or withdrawn"@,
        Some(held) => {
            &&& (held ==> result@ == "placement deadline passed or its watch closed"@)
            &&& (!held ==> result@ == "shard left the lease member"@)
        },
    }
}

pub open spec fn replayed_permit_result<P>(recorded: Option<(ReplayedTransition, P)>, wanted: ReplayedTransition,
    result: Option<P>) -> bool {
    match recorded {
        Some(entry) => {
            &&& (entry.0 == wanted ==> result == Some(entry.1))
            &&& (entry.0 != wanted ==> result is None)
        },
        None => result is None,
    }
}

pub open spec fn operation_custody_entry_result(sandbox_resource: bool, epoch: u64, owner: &str, member: &str,
    result: bool) -> bool {
    result <==> sandbox_resource && epoch > 0 && owner@ == member@
}

pub open spec fn active_grant_kept_result(epoch: u64, write_fence: u64, current_epoch: u64,
    current_write_fence: u64, result: bool) -> bool {
    result <==> epoch == current_epoch && write_fence == current_write_fence
}

pub open spec fn grant_kept_result(pinned: GrantPin<'_>, current: GrantPin<'_>, result: bool) -> bool {
    result <==> {
        &&& pinned.handle@ == current.handle@
        &&& pinned.sandbox@ == current.sandbox@
        &&& pinned.generation == current.generation
        &&& pinned.boot@ == current.boot@
        &&& pinned.home@ == current.home@
        &&& pinned.member@ == current.member@
        &&& pinned.epoch == current.epoch
        &&& pinned.write_fence == current.write_fence
    }
}

pub open spec fn grant_read_result(active: bool, renew: bool, result: GrantRead) -> bool {
    &&& (result is ObserveOperation <==> !active)
    &&& (result is RenewActive <==> active && renew)
}

pub open spec fn undispatched_create_source_result(kind: MajorOpKind, target: TakeoverTarget, result: bool) -> bool {
    match target {
        TakeoverTarget::Allocation { claim_present, controller_present } =>
            result <==> kind is ProvisionSandbox && !claim_present && !controller_present,
        TakeoverTarget::RetainedRuntime => !result,
        TakeoverTarget::AgentSlot => !result,
    }
}

pub open spec fn undispatched_create_read_result(phase: OpExecPhase, result: UndispatchedCreateRead) -> bool {
    result is Unbound <==> phase is Executing
}

pub open spec fn receiver_parent_result(status: SandboxStatus, result: ReceiverParent) -> bool {
    &&& (result is Active <==> status is Active)
    &&& (result is Creating <==> status is Provisioning)
}

pub open spec fn created_generation_result(recorded: Option<u64>, admitted: u64, result: bool) -> bool {
    result <==> recorded == Some(admitted)
}

pub open spec fn cold_native_binding_result(recorded: Option<u64>, admitted: u64, valid_boot: bool, runtime: &str,
    bound: &str, result: bool) -> bool {
    result <==> recorded == Some(admitted) && valid_boot && runtime@ == bound@
}

pub open spec fn home_evidence_result(claim: bool, authority: bool, pool: bool, result: HomeEvidence) -> bool {
    &&& (result is CompareClaim <==> claim && authority)
    &&& (result is Unclaimed <==> !claim && !authority && !pool)
}

pub open spec fn retained_receiver_result(sandbox_resource: bool, runtime: &str, result: bool) -> bool {
    result <==> sandbox_resource && runtime@.len() > 0
}

pub open spec fn cold_create_evidence_result<P>(parent: Option<P>, result: ColdCreateEvidence<P>) -> bool {
    match parent {
        Some(native) => result == ColdCreateEvidence::BoundNative(native),
        None => result is AllocatedRow,
    }
}

pub open spec fn renewal_placement_result(placed: Option<bool>, result: Result<(), &'static str>) -> bool {
    match placed {
        None => result is Err && result->Err_0@ == "its placement is unavailable"@,
        Some(held) => {
            &&& (held ==> result is Ok)
            &&& (!held ==> result is Err && result->Err_0@ == "its placement changed"@)
        },
    }
}

pub open spec fn renewal_answer_result<T, E>(renewed: Result<Option<T>, E>, placed: bool,
    result: RenewalAnswer<T, E>) -> bool {
    match renewed {
        Ok(Some(until)) => {
            &&& (placed ==> result == RenewalAnswer::<T, E>::Continue(until))
            &&& (!placed ==> result is PlacementChanged)
        },
        Ok(None) => result is NotProved,
        Err(error) => result == RenewalAnswer::<T, E>::Unavailable(error),
    }
}

pub open spec fn renewed_send_result<T>(renewed: Option<T>, reply_held: bool, result: RenewedSend<T>) -> bool {
    match renewed {
        None => result is End,
        Some(until) => {
            &&& (reply_held ==> result is ReturnReply)
            &&& (!reply_held ==> result == RenewedSend::Wait(until))
        },
    }
}

pub open spec fn reply_waits_result(renewal_in_flight: bool, result: bool) -> bool {
    result <==> renewal_in_flight
}

pub open spec fn later_deadline_result<T>(previous: T, renewed: T, extension_ns: u128, result: T) -> bool {
    &&& (extension_ns > 0 ==> result == renewed)
    &&& (extension_ns == 0 ==> result == previous)
}

pub open spec fn earlier_deadline_result<T>(until: T, limit: T, excess_ns: u128, result: T) -> bool {
    &&& (excess_ns > 0 ==> result == limit)
    &&& (excess_ns == 0 ==> result == until)
}

pub open spec fn created_receiver_lent_result(undispatched: bool, result: bool) -> bool {
    result <==> !undispatched
}

}
