verus! {

pub open spec fn ownership_acknowledgement_rule(
    protocol: u32, expected_protocol: u32, echoed: OwnerEvidence, retained: OwnerEvidence,
    result: Option<AcknowledgementRefusal>,
) -> bool {
    let received = (echoed.protocol, echoed.agent@, echoed.instance@, echoed.epoch);
    let current = (retained.protocol, retained.agent@, retained.instance@, retained.epoch);
    match result {
        Some(AcknowledgementRefusal::ProtocolMismatch) => protocol != expected_protocol,
        Some(AcknowledgementRefusal::AuthorityLost) => protocol == expected_protocol && received != current,
        None => protocol == expected_protocol && received == current,
    }
}

pub open spec fn ownership_token_rule(
    observed: OwnerEvidence, expected: OwnerEvidence, result: bool,
) -> bool {
    result <==> (observed.protocol, observed.agent@, observed.instance@, observed.epoch)
        == (expected.protocol, expected.agent@, expected.instance@, expected.epoch)
}

pub open spec fn ownership_agent_rule(
    observed: OwnerEvidence, retained: OwnerEvidence, agent: &str, result: bool,
) -> bool {
    result <==> (observed.protocol, observed.agent@, observed.instance@, observed.epoch)
        == (retained.protocol, agent@, retained.instance@, retained.epoch)
        && retained.agent@ == agent@
}

pub open spec fn native_receiver_identity_rule(
    sandbox_id: Option<&str>, generation: Option<u64>, result: Option<(&str, u64)>,
) -> bool {
    let complete = sandbox_id.is_some() && sandbox_id->Some_0@.len() > 0
        && generation.is_some() && generation->Some_0 > 0;
    match result {
        Some((id, admitted_generation)) =>
            complete && id@ == sandbox_id->Some_0@ && admitted_generation == generation->Some_0,
        None => !complete,
    }
}

pub open spec fn ownership_challenge_rule(
    protocol: u32, expected_protocol: u32, lifetime: u64, expected_lifetime: u64,
    nonce_parsed: bool, result: Option<ChallengeRefusal>,
) -> bool {
    let compatible = protocol == expected_protocol && lifetime == expected_lifetime;
    match result {
        None => compatible && nonce_parsed,
        Some(ChallengeRefusal::MalformedNonce) => compatible && !nonce_parsed,
        Some(ChallengeRefusal::LeaseMismatch) => protocol == expected_protocol && lifetime != expected_lifetime,
        Some(ChallengeRefusal::ProtocolMismatch) => protocol != expected_protocol,
    }
}

}
