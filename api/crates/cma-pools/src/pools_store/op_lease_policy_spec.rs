verus! {

pub open spec fn op_lease_fences_rule(
    current: u64,
    admitted: u64,
    result: Result<(i64, Option<i64>), PoolOpLeaseFieldError>,
) -> bool {
    let limit = i64::MAX as int;
    &&& (result is Ok) <==> (current as int <= limit && admitted as int <= limit)
    &&& (result matches Err(error) ==> error.0@ == if current as int > limit {
        "op_fence"@
    } else {
        "admitted_fence"@
    })
    &&& (result matches Ok((write, original)) ==> {
        &&& write as int == current as int
        &&& (original is None) <==> current == admitted
        &&& (original matches Some(fence) ==> fence as int == admitted as int)
    })
}

pub open spec fn op_lease_kind_label_rule(kind: PoolOpKind, label: &str) -> bool {
    &&& (kind is PrepareCandidate ==> label@ == "prepare_candidate"@)
    &&& (kind is PromoteCandidate ==> label@ == "promote_candidate"@)
    &&& (kind is EnsureColdPool ==> label@ == "ensure_cold_pool"@)
    &&& (kind is ResizePool ==> label@ == "resize_pool"@)
    &&& (kind is DrainPool ==> label@ == "drain_pool"@)
    &&& (kind is RetirePool ==> label@ == "retire_pool"@)
}

pub open spec fn op_lease_phase_label_rule(phase: OpExecPhase, label: &str) -> bool {
    &&& (phase is Executing ==> label@ == "executing"@)
    &&& (phase is FencingRollback ==> label@ == "fencing_rollback"@)
}

}
