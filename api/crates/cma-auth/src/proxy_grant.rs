//! Retained authorization from a verified identity proxy assertion.

use layer2_core::{Authorization, StoreError, SubjectId};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Immutable admitted proxy authority, containing no access/refresh token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProxyGrant {
    pub id: [u8; 32],
    pub issuer: String,
    pub service_id: String,
    pub assertion_id: String,
    pub subject: SubjectId,
    pub authorization: Authorization,
    pub owner_incarnation: String,
}

impl ProxyGrant {
    pub fn identity(issuer: &str, service: &str, subject: &SubjectId, assertion: &str) -> [u8; 32] {
        Sha256::digest(
            serde_json::to_vec(&(
                "nyxid-proxy-admission-v1",
                issuer,
                service,
                subject,
                assertion,
            ))
            .expect("string tuple serializes"),
        )
        .into()
    }
    // Also uses custody_rules::custody_identity_matches on both complete digests.
    // formal: core — Check the original authority fields before hashing the canonical JSON tuple and comparing its digest. | custody_rules::proxy_grant_fields_allow_digest
    pub fn validate(&self) -> Result<(), StoreError> {
        if !crate::custody_rules::proxy_grant_fields_allow_digest(
            &self.issuer,
            &self.service_id,
            &self.assertion_id,
            self.subject.as_str(),
            &self.owner_incarnation,
        ) || !crate::custody_rules::custody_identity_matches(
            &self.id,
            &Self::identity(
                &self.issuer,
                &self.service_id,
                &self.subject,
                &self.assertion_id,
            ),
        ) {
            return Err(StoreError::Malformed(
                "invalid NyxID proxy admission".into(),
            ));
        }
        Ok(())
    }
}
