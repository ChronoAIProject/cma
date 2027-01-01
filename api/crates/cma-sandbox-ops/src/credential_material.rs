//! Borrow the original grant, scope, time and generation across the retirement authority boundary.

use crate::credential_material_rules::RetirementVersion;
use layer2_core::sandbox::RetirementAuthorityVersion;

impl From<RetirementAuthorityVersion> for RetirementVersion {
    // formal: no decision — Copy all four original authority fields.
    fn from(version: RetirementAuthorityVersion) -> Self {
        let RetirementAuthorityVersion {
            grant,
            scope,
            granted_at_ms,
            token_generation,
        } = version;
        Self {
            grant,
            scope,
            granted_at_ms,
            token_generation,
        }
    }
}

impl From<RetirementVersion> for RetirementAuthorityVersion {
    // formal: no decision — Copy the authority selected by the retirement rule.
    fn from(version: RetirementVersion) -> Self {
        let RetirementVersion {
            grant,
            scope,
            granted_at_ms,
            token_generation,
        } = version;
        Self {
            grant,
            scope,
            granted_at_ms,
            token_generation,
        }
    }
}
