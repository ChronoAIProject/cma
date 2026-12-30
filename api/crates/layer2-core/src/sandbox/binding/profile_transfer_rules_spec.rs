use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn transfer_request_rule(facts: TransferRequestEvidence, result: bool) -> bool {
    let distinct_partitions = facts.source@ != facts.destination@
        && super::validation::binding_identifier(facts.source, 1)
        && super::validation::binding_identifier(facts.destination, 1);
    let retained_authority = super::validation::binding_identifier(facts.conversation, 8)
        && facts.source_generation > 0 && facts.destination_generation > 0
        && 1 <= facts.agent.spec_bytes().len() <= 128 && facts.manager@.len() > 0;
    let exact_evidence = super::validation::binding_digest_shape(facts.operation_id, true)
        && super::validation::binding_digest_shape(facts.request_digest, true);
    result <==> distinct_partitions && retained_authority && exact_evidence
}

}
