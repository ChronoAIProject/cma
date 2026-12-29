verus! {

pub open spec fn owner_identity_result(
    admitted: OwnerIdentity<'_>, received: OwnerIdentity<'_>, result: bool,
) -> bool {
    result == ((admitted.agent_id@, admitted.instance_id@, admitted.epoch, admitted.protocol)
        == (received.agent_id@, received.instance_id@, received.epoch, received.protocol))
}

pub open spec fn renewal_receipt_result(
    admitted: OwnerIdentity<'_>, received: OwnerIdentity<'_>, expires_at_ms: i64, result: RenewalReceipt,
) -> bool {
    let exact_owner = owner_identity_result(admitted, received, true);
    &&& (result is WrongOwner <==> !exact_owner)
    &&& (result is InvalidDeadline <==> exact_owner && expires_at_ms <= 0)
    &&& (result is Accepted <==> exact_owner && expires_at_ms > 0)
}

pub open spec fn renewal_admission_result(
    current: bool, retained: Option<bool>, result: RenewalAdmission,
) -> bool {
    &&& (result is Refuse <==> !current)
    &&& (result is Start <==> current && retained is None)
    &&& (result is Reuse <==> current && retained == Some(false))
    &&& (result is Replace <==> current && retained == Some(true))
}

pub open spec fn renewal_lifetime_result(
    sample_ms: i64, expires_ms: i64, result: Option<u64>,
) -> bool {
    let delta = expires_ms as int - sample_ms as int;
    &&& (result is Some <==> 0 < delta <= i64::MAX as int)
    &&& (result matches Some(lifetime) ==> sample_ms as int + lifetime as int == expires_ms as int)
}

pub open spec fn local_renewal_result<Deadline>(
    live: bool, future_deadline: Option<Deadline>, result: LocalRenewal<Deadline>,
) -> bool {
    &&& (result is Preserve <==> !live)
    &&& (result is Revoke <==> live && future_deadline is None)
    &&& (result is SetDeadline <==> live && future_deadline is Some)
    &&& (result matches LocalRenewal::SetDeadline(deadline) ==> future_deadline == Some(deadline))
}

pub open spec fn observation_admission_result(
    previous: Option<OwnerIdentity<'_>>, received: OwnerIdentity<'_>,
    count: usize, limit: usize, result: bool,
) -> bool {
    !result <==> count >= limit
        || (previous matches Some(owner) && owner_identity_result(owner, received, false))
}

pub open spec fn member_liveness_result(now_ms: i64, expires_at_ms: i64, result: bool) -> bool {
    !result <==> expires_at_ms <= now_ms
}

pub open spec fn member_claim_result(
    now_ms: i64, expires_at_ms: i64, draining: bool, protocol: u32, expected_protocol: u32,
    owned: u32, capacity: u32, result: bool,
) -> bool {
    !result <==> expires_at_ms <= now_ms || draining || protocol != expected_protocol || owned >= capacity
}

pub open spec fn member_protocol_result(
    now_ms: i64, expires_at_ms: i64, protocol: u32, expected_protocol: u32, result: bool,
) -> bool {
    result <==> expires_at_ms > now_ms && protocol != expected_protocol
}

}
