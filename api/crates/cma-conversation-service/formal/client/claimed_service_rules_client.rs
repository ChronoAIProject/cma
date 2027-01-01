use cma_conversation_types::sandbox::agent_io::AgentResponseStatus;
use vstd::prelude::*;
use cma_conversation_service::claimed_service_rules::rules::{
    admitted_claim, deferred_claim, personal_claim, CallerSubject, ClaimAdmission, DeferredClaimRefusal, StoredActor, StoredOwner,
};

verus! {

pub fn check_personal_claim(
    caller: CallerSubject<'_>, owner: StoredOwner<'_>, actor: StoredActor<'_>, continuation: Option<&u64>,
) {
    let subject = CallerSubject("owner");
    let person = StoredOwner::Person("owner");
    let api = StoredActor::Api { subject: "owner", delegation: Some("delegated") };
    let denied = personal_claim(subject, person, api, None::<&u64>);
    assert(!denied); // checks personal_claim_rule with claimed_service_rules_client::check_personal_claim in claimed_service_rules::personal_execution_requires_an_undelegated_owner
    let accepted = personal_claim(subject, person, StoredActor::Human("owner"), None::<&u64>);
    assert(accepted);
    let result = personal_claim(caller, owner, actor, continuation);
    assert(result ==> continuation is None && owner is Person);
    assert(result ==> actor is Human || actor is Api);
    if result {
        match owner {
            StoredOwner::Person(name) => assert(name@ == caller.0@),
            StoredOwner::Organization => assert(false),
        }
        match actor {
            StoredActor::Api { subject, delegation } => assert(subject@ == caller.0@ && delegation is None),
            StoredActor::Human(subject) => assert(subject@ == caller.0@),
            _ => assert(false),
        }
    }
}

pub fn check_admitted_claim(checked: Result<&u64, u8>, dispatch: Option<&u32>) {
    let replay = admitted_claim(Ok::<_, u8>(&3u64), Some(&8u32));
    assert(replay == ClaimAdmission::Conflict); // checks admitted_claim_rule with claimed_service_rules_client::check_admitted_claim in claimed_service_rules::personal_execution_requires_an_undelegated_owner
    let fresh = admitted_claim(Ok::<_, u8>(&3u64), None::<&u32>);
    assert(fresh == ClaimAdmission::Execute(&3u64));
    let result = admitted_claim(checked, dispatch);
    assert(result is Execute ==> dispatch is None && checked is Ok);
    assert(result is Conflict <==> dispatch is Some || checked is Err);
}

pub fn check_deferred_claim(checked: Result<(), u8>, dispatch: Option<&u64>, status: AgentResponseStatus) {
    let corrupt = deferred_claim(Err::<(), u8>(7), Some(&12u64), AgentResponseStatus::Failed);
    assert(corrupt == Err(DeferredClaimRefusal::Corrupt)); // checks deferred_claim_rule with claimed_service_rules_client::check_deferred_claim in claimed_service_rules::deferred_claim_refuses_corruption_before_existing_dispatch
    let ready = deferred_claim(Ok::<(), u8>(()), None::<&u64>, AgentResponseStatus::Queued);
    assert(ready is Ok);
    let completed = deferred_claim(Ok::<(), u8>(()), None::<&u64>, AgentResponseStatus::Completed);
    assert(completed == Err(DeferredClaimRefusal::Conflict));
    let result = deferred_claim(checked, dispatch, status);
    assert(result is Ok ==> checked is Ok && dispatch is None);
    assert(result is Ok ==> !(status is Completed || status is Failed || status is Cancelled));
}

}
