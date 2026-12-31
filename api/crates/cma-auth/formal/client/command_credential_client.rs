use cma_auth::command_credential_rules::*;
use cma_types::resource_access::{CredentialContext, CredentialSource, ResourceActor};
use cma_types::SubjectId;
use vstd::prelude::*;

verus! {

pub fn check_input_receipt_source() {
    let independent = input_receipt_credential_is_allowed(&CredentialSource::<u64>::Independent { expires_at: None });
    let retained = input_receipt_credential_is_allowed(&CredentialSource::<u64>::Retained);
    assert(independent && !retained); // checks input_receipt_credential_rule with check_input_receipt_source in command_credential::input_receipts_require_independent_custody
}

pub fn check_admission_route() {
    let bound = command_admission_route(&CredentialSource::RequestBoundRead { expires_at: 12u64 });
    let proxy = command_admission_route(&CredentialSource::<u64>::IdentityProxy { grant_digest: [1; 32] });
    let binding = command_admission_route(&CredentialSource::<u64>::Binding);
    assert(bound is RefuseReadCredential && proxy is IdentityProxy && binding is Binding); // checks command_admission_credential_rule with check_admission_route in command_credential::admission_preserves_each_credential_route
}

pub fn check_receipt_route() {
    let delegated = command_receipt_route(&CredentialSource::<u64>::Delegated { grant_digest: [2; 32] });
    let independent = command_receipt_route(&CredentialSource::<u64>::Independent { expires_at: Some(12) });
    let proxy = command_receipt_route(&CredentialSource::<u64>::IdentityProxy { grant_digest: [1; 32] });
    assert(delegated is Delegated && independent is Independent && proxy is Refuse); // checks command_receipt_credential_rule with check_receipt_route in command_credential::receipt_routes_keep_only_supported_custody
}

pub fn check_actor_custody_route(subject: SubjectId, human: SubjectId, grant: String) {
    let api = ResourceActor::Api { subject, delegation_id: None };
    let human = ResourceActor::Human { subject: human };
    let delegated = ResourceActor::Api { subject: SubjectId(String::new()), delegation_id: Some(grant) };
    let api_name = [b'a', b'p', b'i', b':', b'x'];
    let proxy_name = [b'n', b'y', b'x', b'i', b'd', b'-', b'p', b'r', b'o', b'x', b'y', b':', b'x'];
    let other_name = [b'n', b'o', b't', b'-', b'a', b'p', b'i', b':', b'x'];
    let api_route = command_actor_route(&api, &api_name);
    let proxy_route = command_actor_route(&api, &proxy_name);
    let human_refusal = command_actor_route(&human, &api_name);
    let human_personal = command_actor_route(&human, &other_name);
    let delegated_route = command_actor_route(&delegated, &proxy_name);
    assert(human_refusal is Refuse); // checks command_actor_custody_rule with check_actor_custody_route in command_credential::actor_custody_applies_the_exact_namespace_and_grant
    assert(api matches ResourceActor::Api { subject, .. }
        && api_route == CommandActorRoute::Api(&subject)
        && proxy_route == CommandActorRoute::Proxy(&subject));
    assert(human matches ResourceActor::Human { subject }
        && human_personal == CommandActorRoute::Personal(&subject));
    assert(delegated matches ResourceActor::Api { subject, delegation_id: Some(grant) }
        && delegated_route matches CommandActorRoute::Delegated(actual, grant_text)
        && *actual == subject && grant_text@ == grant@);
}

pub fn check_actor_custody_standing() {
    let human = ResourceActor::Human { subject: SubjectId("a".to_owned()) };
    let missing = ResourceActor::Human { subject: SubjectId("".to_owned()) };
    let authority = [b'x'];
    let checked = command_actor_plan(&human, &authority, true);
    let bypassed = command_actor_plan(&human, &authority, false);
    let blank = command_actor_plan(&missing, &authority, true);
    proof {
        reveal_strlit("a");
        reveal_strlit("");
        assert(exists |i: int| 0 <= i < "a"@.len() && !(#[trigger] "a"@[i]).is_whitespace()) by {
            assert("a"@[0] == 'a' && !'a'.is_whitespace());
        }
    }
    assert(human matches ResourceActor::Human { subject } && checked.standing_subject == Some(&subject) && bypassed.standing_subject is None && blank.standing_subject is None); // checks command_actor_plan_rule with check_actor_custody_standing in command_credential::actor_custody_checks_only_the_requested_ordinary_subject
    assert(human matches ResourceActor::Human { subject } && checked.custody == CommandActorRoute::Personal(&subject) && bypassed.custody == checked.custody);
}

pub fn check_human_attempt() {
    let timely = human_command_attempt(0, HumanCommandAttempt::<u8, u8>::Verified {
        output: 3, remaining_nanos: Some(1),
    });
    let late = human_command_attempt(0, HumanCommandAttempt::<u8, u8>::Verified {
        output: 3, remaining_nanos: Some(0),
    });
    let first = human_command_attempt(0, HumanCommandAttempt::<u8, u8>::Rotated(7));
    let second = human_command_attempt(1, HumanCommandAttempt::<u8, u8>::Rotated(7));
    let revoked = human_command_attempt(1, HumanCommandAttempt::<u8, u8>::Revoked);
    assert(second is Unavailable); // checks human_command_attempt_rule with check_human_attempt in command_credential::deferred_human_attempt_keeps_deadline_and_first_rotation
    assert(timely == HumanCommandDecision::Return(3));
    assert(late is Unavailable);
    assert(first == HumanCommandDecision::Retry(7));
    assert(revoked is Revoked);
}

pub fn check_retained_human_subject() {
    let present = retained_human_subject(Ok::<Option<u16>, u8>(Some(17)));
    let removed = retained_human_subject(Ok::<Option<u16>, u8>(None));
    let failed = retained_human_subject(Err::<Option<u16>, u8>(2));
    assert(present == RetainedSubjectRead::Present(17) && removed is Revoked && failed is Unavailable); // checks retained_human_subject_rule with check_retained_human_subject in command_credential::retained_human_subject_distinguishes_absence_from_failure
}

pub fn check_human_request_custody() {
    let original = human_request_custody_matches("a", "a", Some("x"), "x");
    let other_actor = human_request_custody_matches("b", "a", Some("x"), "x");
    let other_token = human_request_custody_matches("a", "a", Some("y"), "x");
    let absent = human_request_custody_matches("a", "a", None, "x");
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
        reveal_strlit("x");
        reveal_strlit("y");
    }
    assert(original && !other_actor && !other_token && !absent); // checks human_request_custody_rule with check_human_request_custody in command_credential::human_request_custody_uses_both_original_values
}

pub fn check_owner_service_actor() {
    let caller = SubjectId("owner".to_owned());
    let human = ResourceActor::Human { subject: SubjectId("owner".to_owned()) };
    let delegated = ResourceActor::Api {
        subject: SubjectId("owner".to_owned()),
        delegation_id: Some("grant".to_owned()),
    };
    let unrelated = ResourceActor::Api {
        subject: SubjectId("other".to_owned()),
        delegation_id: None,
    };
    let same = owner_service_actor_matches(&human, &caller);
    let delegate = owner_service_actor_matches(&delegated, &caller);
    let other = owner_service_actor_matches(&unrelated, &caller);
    proof { reveal_strlit("owner"); reveal_strlit("other"); }
    assert(same && !delegate && !other); // checks owner_service_actor_rule with check_owner_service_actor in command_credential::owner_service_actor_must_be_the_same_ordinary_subject
}

pub fn check_owner_service_custody() {
    let retained = owner_service_custody(&CredentialSource::<u64>::Retained);
    let timed = owner_service_custody(&CredentialSource::Independent { expires_at: Some(1u64) });
    let unbounded = owner_service_custody(&CredentialSource::<u64>::Independent { expires_at: None });
    let binding = owner_service_custody(&CredentialSource::<u64>::Binding);
    assert(retained is RetainedPersonal && timed is Independent && unbounded is Refuse && binding is Refuse); // checks owner_service_custody_rule with check_owner_service_custody in command_credential::owner_service_custody_requires_retained_or_finite_independent
}

pub fn check_owner_service_credential(
    original: &CredentialContext,
    changed: &CredentialContext,
)
    requires
        original.issuer@ == changed.issuer@,
        original.subject.0@ == changed.subject.0@,
        original.credential_id@ != changed.credential_id@,
{
    let same = owner_service_credential_matches(Some(original), original);
    let different = owner_service_credential_matches(Some(changed), original);
    let absent = owner_service_credential_matches(None, original);
    assert(same && !different && !absent); // checks owner_service_credential_rule with check_owner_service_credential in command_credential::owner_service_credential_compares_all_original_fields
}

pub fn check_owner_service_namespace() {
    let identity = owner_service_authority_id("api:fixture");
    proof { reveal_strlit("owner-"); reveal_strlit("api:fixture"); reveal_strlit("owner-api:fixture"); }
    assert(identity@ =~= "owner-api:fixture"@); // checks owner_service_authority_rule with check_owner_service_namespace in command_credential::owner_service_namespace_preserves_the_original_authority
}

}
