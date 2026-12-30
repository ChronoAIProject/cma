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


pub open spec fn transfer_authority_rule(
    source_id: &str, destination_id: &str, manager: &str, owner: &str,
    organization_owned: bool, source: TransferBindingOwner, destination: TransferBindingOwner,
    result: bool,
) -> bool {
    let authority = (manager@, owner@, organization_owned);
    let source_authority = (source.manager@, source.owner@, source.organization_owned);
    let destination_authority = (destination.manager@, destination.owner@, destination.organization_owned);
    result <==> (source.binding@ == source_id@ && destination.binding@ == destination_id@
        && source_authority == authority && destination_authority == authority)
}

pub open spec fn transfer_receipt_rule(
    receipt: TransferReceiptEvidence, source: TransferSource, result: bool,
) -> bool {
    let requested_source = (receipt.requested_owner@, receipt.requested_source@,
        receipt.requested_source_generation, receipt.requested_source_agent@,
        receipt.recorded_source_conversation@);
    let observed_source = (source.owner@, source.binding@, source.generation,
        source.agent@, source.conversation@);
    let successor = receipt.destination_generation == receipt.requested_destination_generation
        && receipt.destination_agent@ != source.agent@
        && receipt.destination_agent@.len() > 0 && receipt.destination_worktree@.len() > 0;
    result <==> (source.retired && requested_source == observed_source && successor)
}

}
