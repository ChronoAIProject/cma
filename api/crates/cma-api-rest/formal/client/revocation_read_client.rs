use cma_api_rest::revocation_read_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_revocation_reference(resource: RevocationResource<u16>, operation: u32, share: u8, revision: u64) {
    let actual = revocation_reference(resource, operation, share, revision);
    assert(actual.operation == operation && actual.share == share && actual.revision == revision); // checks revocation_reference_rule with revocation_read_client::check_revocation_reference in revocation_status_reads_keep_original_identity
    let agent = revocation_reference(RevocationResource::Agent(8u16), 10u32, 12u8, 14);
    let sandbox = revocation_reference(RevocationResource::Sandbox(9u16), 11u32, 13u8, 15);
    assert(agent.kind == "agent" && agent.identity == 8 && sandbox.kind == "sandbox" && sandbox.identity == 9);
}

pub fn check_revocation_read_query(query: Result<u16,u8>) {
    let actual = revocation_read_query(query);
    assert(actual.is_some() == (query is Ok)); // checks revocation_read_query_rule with revocation_read_client::check_revocation_read_query in revocation_status_reads_keep_original_identity
    let accepted = revocation_read_query(Ok::<u16,u8>(17));
    let refused = revocation_read_query(Err::<u16,u8>(18));
    assert(accepted == Some(17) && refused.is_none());
}

pub fn check_revocation_read_service(selector: Result<u16,u8>, service: Option<u32>) {
    let actual = revocation_read_service(selector, service);
    assert(selector is Err ==> actual == Err(RevocationReadError::Selector(selector->Err_0))); // checks revocation_read_service_rule with revocation_read_client::check_revocation_read_service in revocation_status_reads_keep_original_identity
    let accepted = revocation_read_service(Ok::<u16,u8>(9), Some(11u32));
    let refused = revocation_read_service(Err::<u16,u8>(13), None::<u32>);
    assert(accepted == Ok((9,11)) && refused == Err(RevocationReadError::Selector(13)));
}

}
