verus! {

pub open spec fn permit_admission_fields(
    request: &MutationRequest,
    result: (&str, &PoolOpLease, &PoolMutationPermit, i64, i64),
) -> bool {
    &&& result.0@ == request.pool_id@
    &&& result.1 == request.lease
    &&& result.2 == request.permit
    &&& result.3 == request.margin_ms
    &&& result.4 == request.now_ms
}

pub open spec fn permit_settlement_fields(pool_id: &str, permit_id: &str, result: (&str, &str)) -> bool {
    &&& result.0@ == pool_id@
    &&& result.1@ == permit_id@
}

pub open spec fn permit_read_field(pool_id: &str, result: &str) -> bool {
    result@ == pool_id@
}

}
