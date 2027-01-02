verus! {

pub open spec fn prepared_owned_runtime_result(
    reserved: Option<&RuntimeBinding>, sandbox: Option<&RuntimeBinding>, equal: bool,
) -> bool {
    use cma_sandbox_domain::runtime_binding::exact_runtime_binding_fields;
    let both_bound = reserved is Some && sandbox is Some;
    &&& (equal ==> both_bound)
    &&& (both_bound ==> {
        let left = exact_runtime_binding_fields(reserved->0);
        let right = exact_runtime_binding_fields(sandbox->0);
        equal <==> (left.0, left.1, left.2, left.3) == (right.0, right.1, right.2, right.3)
    })
}

pub open spec fn prepared_checkpoint_cas_result<P>(
    observed: PreparedCheckpointObservation<P>, step: PreparedCheckpointStep<P>,
) -> bool {
    match observed {
        PreparedCheckpointObservation::Phase(phase) => {
            &&& (step is BuildPhaseSelector <==> phase is FencingRollback)
            &&& (step is Conflict <==> !(phase is FencingRollback))
        },
        PreparedCheckpointObservation::Kind(kind) => {
            &&& (step is Prepared <==> kind is ClaimPreparedSandbox)
            &&& (step is DetachedOnly <==> kind is ProvisionSandbox)
            &&& (step is Conflict <==> !(kind is ClaimPreparedSandbox || kind is ProvisionSandbox))
        },
        PreparedCheckpointObservation::Prior(prior) => {
            &&& (step is RequireAbsent <==> prior is None)
            &&& (prior matches Some(original) ==> step == PreparedCheckpointStep::RequireOriginal(original))
        },
        PreparedCheckpointObservation::WriteMatched(matched) => {
            &&& (step is Applied <==> matched == 1)
            &&& (step is Superseded <==> matched != 1)
        },
    }
}

pub open spec fn prepared_publication_receipt_result(
    kind: MajorOpKind,
    current_fence: u64,
    original_key: &str,
    reply_fence: u64,
    reply_key: &str,
    accepted: bool,
) -> bool {
    accepted <==> (kind is ClaimPreparedSandbox
        && (reply_fence, reply_key@) == (current_fence, original_key@))
}

pub open spec fn prepared_rollback_read_result(
    kind: MajorOpKind, phase: OpExecPhase, allowed: bool,
) -> bool {
    (allowed ==> kind is ClaimPreparedSandbox)
        && (kind is ClaimPreparedSandbox ==> (allowed <==> phase is FencingRollback))
}

}
