use cma_sandbox_ops::agent_skills::authority_rules::*;
use cma_sandbox_ops::credential_material_rules::{
    credential_authority_identity_matches, CredentialAuthorityIdentity,
};

#[test]
fn ornn_credential_checks_scope_and_the_exact_current_record() {
    let authority = CredentialAuthorityIdentity {
        generation: 1,
        provider_key_id: "original",
        provider_state_version: 2,
        issued_at: "issued",
        expires_at: "expires",
        grant_fingerprint: "grant",
    };
    assert!(matches!(
        ornn_credential_admission(false, &["ornn-api"], Some(authority)),
        Admission::InvalidScope
    ));
    assert!(matches!(
        ornn_credential_admission(true, &["ornn-api-preview"], Some(authority)),
        Admission::InvalidScope
    ));
    assert!(matches!(
        ornn_credential_admission(true, &["ornn-api"], None),
        Admission::MissingAuthority
    ));
    let Admission::Read(admitted) =
        ornn_credential_admission(true, &["other", "ornn-api"], Some(authority))
    else {
        panic!("the admitted Ornn reach must read its current authority");
    };
    assert!(credential_authority_identity_matches(admitted, authority));
    let foreign = CredentialAuthorityIdentity {
        grant_fingerprint: "different",
        ..authority
    };
    assert!(!credential_authority_identity_matches(admitted, foreign));
    let custody = |owner, authority| Custody {
        sandbox: "sandbox",
        owner,
        authority,
    };
    assert!(ornn_credential_material(
        custody("owner", authority),
        custody("owner", admitted),
        "value"
    ));
    assert!(!ornn_credential_material(
        custody("other", authority),
        custody("owner", admitted),
        "value"
    ));
    assert!(!ornn_credential_material(
        custody("owner", foreign),
        custody("owner", admitted),
        "value"
    ));
    assert!(!ornn_credential_material(
        custody("owner", authority),
        custody("owner", admitted),
        ""
    ));
}
