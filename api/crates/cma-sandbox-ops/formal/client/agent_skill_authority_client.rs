use cma_sandbox_ops::agent_skills::authority_rules::*;
use cma_sandbox_ops::credential_material_rules::{credential_authority_identity_matches, CredentialAuthorityIdentity};
use vstd::prelude::*;

verus! {

pub fn check_ornn_credential_admission_rule(current: CredentialAuthorityIdentity) {
    let disabled = ornn_credential_admission(false, &["ornn-api"], Some(current));
    assert(disabled is InvalidScope); // checks ornn_credential_admission_rule with agent_skill_authority_client::check_ornn_credential_admission_rule in agent_skill_authority::ornn_credential_checks_scope_and_the_exact_current_record
    let prefixed = ornn_credential_admission(true, &["ornn-api-preview"], Some(current));
    assert(prefixed is InvalidScope);
    let exact_reach: &[&str] = &["ornn-api"];
    assert(exact_reach@[0]@ == "ornn-api"@);
    let missing = ornn_credential_admission(true, exact_reach, None);
    assert(missing is MissingAuthority);
    let after_other: &[&str] = &["other", "ornn-api"];
    assert(after_other@[1]@ == "ornn-api"@);
    let admitted = ornn_credential_admission(true, after_other, Some(current));
    assert(admitted is Read);
    match admitted {
        Admission::Read(observed) => {
            assert(observed.generation == current.generation);
            assert(observed.provider_state_version == current.provider_state_version);
        }
        _ => assert(false),
    }
}

pub fn check_ornn_credential_material_rule(authority: CredentialAuthorityIdentity) {
    proof! {
        reveal_strlit("");
        reveal_strlit("value");
    }
    let expected = Custody { sandbox: "original", owner: "alice", authority };
    let foreign = Custody { sandbox: "original", owner: "bob", authority };
    let allowed = ornn_credential_material(foreign, expected, "value");
    assert(!allowed); // checks ornn_credential_material_rule with agent_skill_authority_client::check_ornn_credential_material_rule in agent_skill_authority::ornn_credential_checks_scope_and_the_exact_current_record
    let expected = Custody { sandbox: "original", owner: "alice", authority };
    let observed = Custody { sandbox: "original", owner: "alice", authority };
    let empty = ornn_credential_material(observed, expected, "");
    assert(!empty);
    let expected = Custody { sandbox: "original", owner: "alice", authority };
    let observed = Custody { sandbox: "original", owner: "alice", authority };
    let exact = ornn_credential_material(observed, expected, "value");
    assert(exact);
}

pub fn check_credential_authority_identity_matches_rule(
    observed: CredentialAuthorityIdentity, admitted: CredentialAuthorityIdentity,
) {
    let matched = credential_authority_identity_matches(observed, admitted);
    let ghost exact = observed.generation == admitted.generation
        && observed.provider_key_id@ == admitted.provider_key_id@
        && observed.provider_state_version == admitted.provider_state_version
        && observed.issued_at@ == admitted.issued_at@
        && observed.expires_at@ == admitted.expires_at@
        && observed.grant_fingerprint@ == admitted.grant_fingerprint@;
    assert(matched == exact); // checks credential_authority_identity_matches_rule with agent_skill_authority_client::check_credential_authority_identity_matches_rule in agent_skill_authority::ornn_credential_checks_scope_and_the_exact_current_record
}

}
