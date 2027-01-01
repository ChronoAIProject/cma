use cma_core_store::agent_capacity_recovery::accepted_authority::rules::*;
use cma_core_store::agent_capacity_recovery::accepted_owner::RecoveryOwner;
use cma_types::{resource_access::ResourceOwner, SubjectId};
use vstd::prelude::*;

verus! {

fn each_owner_keeps_its_kind(person: SubjectId, organization: SubjectId) {
    let ghost (one, other) = (person.0@, organization.0@);
    let person = ResourceOwner::Person { subject: person };
    let organization = ResourceOwner::Organization { subject: organization };
    let owner = recovery_owner(&person);
    let foreign = recovery_owner(&organization);
    assert((owner matches RecoveryOwner::Person(text) && text@ == one) && (foreign matches RecoveryOwner::Organization(text) && text@ == other)); // checks recovery_resource_owner_rule with recovery_accepted_authority_client::each_owner_keeps_its_kind in recovery_accepted_authority::each_owner_keeps_its_kind
}

fn only_a_recorded_result_is_handed_on() {
    let recorded = recorded_result(Some(7u64));
    let absent = recorded_result(None::<u64>);
    assert(recorded is Ok && recorded->Ok_0 == 7u64 && absent is Err); // checks recovery_recorded_result_rule with recovery_accepted_authority_client::only_a_recorded_result_is_handed_on in recovery_accepted_authority::only_a_recorded_result_is_handed_on
}

} // verus!
