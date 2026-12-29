verus! {
pub open spec fn barrier_admission_rule(request: &BarrierRequestV1) -> ProtocolResult<()> {
    if request.protocol != 1 {
        Err(ProtocolError::Unsupported)
    } else {
        member_identity_rule(&request.member)
    }
}
}
