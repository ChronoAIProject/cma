use crate::credential_material_rules::{
    credential_authority_identity_matches, CredentialAuthorityIdentity,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("authority_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Admission<'a> {
    InvalidScope,
    MissingAuthority,
    Read(CredentialAuthorityIdentity<'a>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Custody<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub authority: CredentialAuthorityIdentity<'a>,
}

// Rule — Read only the original current authority of a delivered credential with the exact Ornn reach.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ornn_credential_admission_rule(delivered, services, current, result)))]
pub fn ornn_credential_admission<'a>(
    delivered: bool,
    services: &[&str],
    current: Option<CredentialAuthorityIdentity<'a>>,
) -> Admission<'a> {
    if !delivered {
        return Admission::InvalidScope;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant delivered, i <= services.len(),
            forall|j: int| 0 <= j < i ==> #[trigger] services@[j]@ != "ornn-api"@,
        decreases services.len() - i,
    ))]
    while i < services.len() {
        if services[i] == "ornn-api" {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(exists|j: int| 0 <= j < services@.len()
                    && #[trigger] services@[j]@ == "ornn-api"@) by {
                    assert(services@[i as int]@ == "ornn-api"@);
                }
            }
            return match current {
                Some(authority) => Admission::Read(authority),
                None => Admission::MissingAuthority,
            };
        }
        i += 1;
    }
    Admission::InvalidScope
}

// Rule — Usable material retains the admitted Sandbox, owner, and complete authority and has a nonempty trimmed secret.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ornn_credential_material_rule(observed, admitted, trimmed, result)))]
pub fn ornn_credential_material(
    observed: Custody<'_>,
    admitted: Custody<'_>,
    trimmed: &str,
) -> bool {
    observed.sandbox == admitted.sandbox
        && observed.owner == admitted.owner
        && credential_authority_identity_matches(observed.authority, admitted.authority)
        && !trimmed.is_empty()
}
