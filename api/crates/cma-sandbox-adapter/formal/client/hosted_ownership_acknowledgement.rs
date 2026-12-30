use cma_sandbox_adapter::{acknowledgement_refusal, lease_owner_matches, owners_match, AcknowledgementRefusal, OwnerEvidence};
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

}
