//! Validate peer identity and intended recipient before observation custody.
use super::*;

pub(super) async fn verify(
    relay: &Relay,
    request: &Request,
    bytes: &[u8],
    id: &AgentId,
    trace: &mut Option<OpenTrace>,
) -> Result<Option<authentication::Proof>, Response> {
    let mut proofs = request.headers().get_all(PROOF).iter();
    let Some(raw) = proofs.next() else {
        return Ok(None);
    };
    let forbidden = || StatusCode::FORBIDDEN.into_response();
    if proofs.next().is_some() {
        return Err(forbidden());
    }
    let proof = relay
        .authentication
        .verify(
            raw.to_str().map_err(|_| forbidden())?,
            request.method(),
            request.uri(),
            ingress::headers(request),
            bytes,
        )
        .map_err(|_| forbidden())?;
    if let Some(trace) = trace {
        trace.peer_verified = true;
    }
    if proof.owner.agent_id != *id || proof.owner.instance_id != relay.coordinator.instance_id {
        return Err(trace::refuse(
            trace.as_ref(),
            Decision::PeerOwnerMismatch,
            None,
            Some(proof.owner.epoch),
        ));
    }
    let membership = bounded(relay.coordinator.store.membership())
        .await
        .map_err(|_| trace::refuse(trace.as_ref(), Decision::MembershipUnavailable, None, None))?;
    if membership.require_compatible().is_err()
        || !membership.members.iter().any(|member| {
            member.instance_id == proof.sender
                && member.is_live(membership.now_ms)
                && !member.draining
        })
    {
        return Err(forbidden());
    }
    Ok(Some(proof))
}
