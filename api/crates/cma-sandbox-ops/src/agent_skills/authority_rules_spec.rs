verus! {

pub open spec fn ornn_credential_admission_rule(
    delivered: bool,
    services: &[&str],
    current: Option<CredentialAuthorityIdentity>,
    result: Admission,
) -> bool {
    let reaches_ornn = delivered
        && exists|j: int| 0 <= j < services@.len() && #[trigger] services@[j]@ == "ornn-api"@;
    match result {
        Admission::InvalidScope => !reaches_ornn,
        Admission::MissingAuthority => reaches_ornn && current is None,
        Admission::Read(authority) => reaches_ornn && current == Some(authority),
    }
}

pub open spec fn ornn_credential_material_rule(
    observed: Custody,
    admitted: Custody,
    trimmed: &str,
    result: bool,
) -> bool {
    use crate::credential_material_rules::credential_authority_facts;
    result <==> (
        (observed.sandbox@, observed.owner@, credential_authority_facts(observed.authority))
            == (admitted.sandbox@, admitted.owner@, credential_authority_facts(admitted.authority))
        && trimmed@.len() > 0
    )
}

}
