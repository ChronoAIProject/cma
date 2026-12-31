use cma_api_rest::agent_access_approval::{
    access_approval, access_credential, access_services_distinct, AccessApproval,
};
use cma_types::SubjectId;
use vstd::prelude::*;

verus! {

pub fn check_access_credential(input: &str) {
    let selected = access_credential(Some(input));
    assert(if input@.len() > 0 { selected == Some(input) } else { selected.is_none() }); // checks access_credential_rule with agent_access_approval_client::check_access_credential in agent_access_credential_preserves_nonempty_input

    let missing = access_credential(None);
    let empty = access_credential(Some(""));
    let space = access_credential(Some(" "));
    proof {
        reveal_strlit("");
        reveal_strlit(" ");
    }
    assert(missing.is_none() && empty.is_none() && space == Some(" "));
}

pub fn check_access_approval(subject: &SubjectId, owner: SubjectId, other_owner: SubjectId)
    requires owner.0@ == subject.0@, other_owner.0@ != subject.0@,
{
    let signed = access_approval(None::<u8>, Some((owner, 7u16)), None, subject);
    let wrong_owner = access_approval(None::<u8>, Some((other_owner, 9u16)), Some("direct"), subject);
    assert(signed == AccessApproval::Signed(owner, 7u16) && wrong_owner is Refused); // checks access_approval_rule with agent_access_approval_client::check_access_approval in agent_access_approval_preserves_credential_precedence

    let github = access_approval(Some(41u8), None::<(SubjectId, u16)>, Some("direct"), subject);
    let missing = access_approval(Some(41u8), None::<(SubjectId, u16)>, Some(""), subject);
    let direct = access_approval(None::<u8>, None::<(SubjectId, u16)>, Some("direct"), subject);
    proof {
        reveal_strlit("");
        reveal_strlit("direct");
    }
    assert(github == AccessApproval::GitHub(41u8, "direct"));
    assert(missing is Refused);
    assert(direct == AccessApproval::Direct("direct"));
}

pub fn check_access_services(services: &[String]) {
    let result = access_services_distinct(services);
    assert(result <==> (forall |i: int, j: int| 0 <= i < j < services@.len() ==> (#[trigger] services@[i])@ != (#[trigger] services@[j])@)); // checks access_services_rule with agent_access_approval_client::check_access_services in agent_access_scope_refuses_duplicate_services
}

}
