use cma_sandbox_adapter::{
    acknowledgement_refusal, challenge_refusal, lease_owner_matches, native_receiver_identity,
    owners_match, AcknowledgementRefusal, ChallengeRefusal, OwnerEvidence,
};
use vstd::prelude::*;

verus! {

pub fn check_ownership_acknowledgement(
    protocol: u32, expected: u32, echoed: OwnerEvidence, retained: OwnerEvidence,
) {
    let actual = acknowledgement_refusal(protocol, expected, echoed, retained);
    let current = OwnerEvidence { protocol: 1, agent: "agent", instance: "member", epoch: 4 };
    let foreign = OwnerEvidence { epoch: 3, ..current };
    let accepted = acknowledgement_refusal(1, 1, current, current);
    let wrong_owner = acknowledgement_refusal(1, 1, foreign, current);
    let wrong_both = acknowledgement_refusal(2, 1, foreign, current);
    let ghost same = echoed.protocol == retained.protocol && echoed.agent@ == retained.agent@
        && echoed.instance@ == retained.instance@ && echoed.epoch == retained.epoch;
    let ghost correct = match actual {
        None => protocol == expected && same,
        Some(AcknowledgementRefusal::AuthorityLost) => protocol == expected && !same,
        Some(AcknowledgementRefusal::ProtocolMismatch) => protocol != expected,
    };
    assert(correct && accepted is None
        && (wrong_owner matches Some(AcknowledgementRefusal::AuthorityLost))
        && (wrong_both matches Some(AcknowledgementRefusal::ProtocolMismatch))); // checks ownership_acknowledgement_rule with hosted_ownership_acknowledgement::check_ownership_acknowledgement in hosted::provider_transport::ownership::acknowledgement_tests::acknowledgement_protocol_has_priority_over_owner_mismatch
}

pub fn check_ownership_token(observed: OwnerEvidence, retained: OwnerEvidence) {
    let actual = owners_match(observed, retained);
    let current = OwnerEvidence { protocol: 1, agent: "agent", instance: "member", epoch: 4 };
    let accepted = owners_match(current, current);
    let wrong_epoch = owners_match(OwnerEvidence { epoch: 3, ..current }, current);
    let wrong_member = owners_match(OwnerEvidence { instance: "other", ..current }, current);
    let ghost same = observed.protocol == retained.protocol && observed.agent@ == retained.agent@
        && observed.instance@ == retained.instance@ && observed.epoch == retained.epoch;
    assert(actual == same && accepted && !wrong_epoch && !wrong_member); // checks ownership_token_rule with hosted_ownership_acknowledgement::check_ownership_token in hosted::provider_transport::ownership::acknowledgement_tests::acknowledgement_protocol_has_priority_over_owner_mismatch
}

pub fn check_ownership_agent(observed: OwnerEvidence, retained: OwnerEvidence, requested: &str) {
    let actual = lease_owner_matches(observed, retained, requested);
    let current = OwnerEvidence { protocol: 1, agent: "agent", instance: "member", epoch: 4 };
    let foreign = OwnerEvidence { agent: "other", ..current };
    let accepted = lease_owner_matches(current, current, "agent");
    let wrong_owner = lease_owner_matches(foreign, current, "agent");
    let wrong_requested = lease_owner_matches(current, current, "other");
    let ghost same = observed.protocol == retained.protocol && observed.agent@ == retained.agent@
        && observed.instance@ == retained.instance@ && observed.epoch == retained.epoch;
    assert(actual == (same && retained.agent@ == requested@) && accepted && !wrong_owner
        && !wrong_requested); // checks ownership_agent_rule with hosted_ownership_acknowledgement::check_ownership_agent in hosted::provider_transport::ownership::acknowledgement_tests::acknowledgement_protocol_has_priority_over_owner_mismatch
}

pub fn check_native_receiver_identity(id: Option<&str>, generation: Option<u64>) {
    proof {
        reveal_strlit("sandbox-one");
        reveal_strlit("sandbox-two");
        reveal_strlit("");
    }
    let actual = native_receiver_identity(id, generation);
    let first = native_receiver_identity(Some("sandbox-one"), Some(1));
    let last = native_receiver_identity(Some("sandbox-two"), Some(u64::MAX));
    let no_id = native_receiver_identity(None, Some(1));
    let empty_id = native_receiver_identity(Some(""), Some(1));
    let no_generation = native_receiver_identity(Some("sandbox-one"), None);
    let zero_generation = native_receiver_identity(Some("sandbox-one"), Some(0));
    let ghost exact = match (id, generation, actual) {
        (Some(input_id), Some(input_generation), Some((accepted, epoch))) =>
            input_id@.len() > 0 && input_generation > 0 && accepted@ == input_id@ && epoch == input_generation,
        (Some(input_id), Some(input_generation), None) => input_id@.len() == 0 || input_generation == 0,
        (_, _, None) => true,
        _ => false,
    };
    let ghost first_identity = match first { Some((id, generation)) => id@ == "sandbox-one"@ && generation == 1, None => false };
    let ghost last_identity = match last { Some((id, generation)) => id@ == "sandbox-two"@ && generation == u64::MAX, None => false };
    assert(exact && first_identity && last_identity && no_id is None && empty_id is None && no_generation is None && zero_generation is None); // checks native_receiver_identity_rule with hosted_ownership_acknowledgement::check_native_receiver_identity in hosted::provider_transport::native_transport::tests::runtime_fixture::ownership_failures::incomplete_native_agent_receiver_is_refused_before_custody_or_challenge
}

pub fn check_ownership_challenge(protocol: u32, expected: u32, ms: u64, expected_ms: u64, parsed: bool) {
    let actual = challenge_refusal(protocol, expected, ms, expected_ms, parsed);
    let accepted = challenge_refusal(1, 1, 10_000, 10_000, true);
    let all_wrong = challenge_refusal(2, 1, 10_001, 10_000, false);
    let remaining_wrong = challenge_refusal(1, 1, 10_001, 10_000, false);
    let wrong_nonce = challenge_refusal(1, 1, 10_000, 10_000, false);
    let ghost exact = match actual {
        None => protocol == expected && ms == expected_ms && parsed,
        Some(ChallengeRefusal::MalformedNonce) => parsed == false && protocol == expected && ms == expected_ms,
        Some(ChallengeRefusal::ProtocolMismatch) => protocol != expected,
        Some(ChallengeRefusal::LeaseMismatch) => protocol == expected && ms != expected_ms,
    };
    assert(exact && accepted is None && (all_wrong matches Some(ChallengeRefusal::ProtocolMismatch)) && (remaining_wrong matches Some(ChallengeRefusal::LeaseMismatch)) && (wrong_nonce matches Some(ChallengeRefusal::MalformedNonce))); // checks ownership_challenge_rule with hosted_ownership_acknowledgement::check_ownership_challenge in hosted::provider_transport::tests::ownership::invalid_nonce_and_wrong_acknowledged_owner_are_distinct_safe_failures
}

}
