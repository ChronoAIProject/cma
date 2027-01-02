verus! {

pub open spec fn credential_authority_facts(
    authority: CredentialAuthorityIdentity,
) -> (u64, Seq<char>, i64, Seq<char>, Seq<char>, Seq<char>) {
    (
        authority.generation, authority.provider_key_id@, authority.provider_state_version,
        authority.issued_at@, authority.expires_at@, authority.grant_fingerprint@,
    )
}

pub open spec fn credential_authority_identity_matches_rule(
    observed: CredentialAuthorityIdentity, admitted: CredentialAuthorityIdentity, matched: bool,
) -> bool {
    matched == (credential_authority_facts(observed) == credential_authority_facts(admitted))
}

}
