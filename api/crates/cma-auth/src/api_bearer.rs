//! Exact, nonrenewable API credential custody, independent of browser sign-in.

use super::{
    custody_rules::{
        custody_identity_matches, invalid_bearer, observe_bearer_clock, observe_bearer_fields,
    },
    SecretDigest, SecretValue,
};
use layer2_core::{StoreError, SubjectId};
use sha2::{Digest as _, Sha256};
use std::time::SystemTime;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiBearerCustody {
    pub id: SecretDigest,
    pub issuer: String,
    pub subject: SubjectId,
    pub credential_id: String,
    pub access_token: SecretValue,
    /// Exact provider-verified token expiry. Repeated admission cannot extend it.
    pub expires_at: Option<SystemTime>,
}

impl ApiBearerCustody {
    pub fn new(
        issuer: String,
        subject: SubjectId,
        credential_id: String,
        access_token: SecretValue,
        expires_at: impl Into<Option<SystemTime>>,
    ) -> Result<Self, StoreError> {
        let record = Self {
            id: Self::identity(&issuer, &subject, &credential_id)?,
            issuer,
            subject,
            credential_id,
            access_token,
            expires_at: expires_at.into(),
        };
        record.validate()?;
        Ok(record)
    }

    pub fn identity(
        issuer: &str,
        subject: &SubjectId,
        credential_id: &str,
    ) -> Result<SecretDigest, StoreError> {
        let bytes =
            serde_json::to_vec(&("cma-api-bearer-custody-v1", issuer, subject, credential_id))
                .map_err(|_| invalid_bearer())?;
        Ok(SecretDigest::from_bytes(Sha256::digest(bytes).into()))
    }

    // Also applies custody_rules::observe_bearer_clock, BearerCustodyFields::validate and custody_rules::custody_identity_matches.
    // formal: core — Apply the observed clock and exact field checks before recomputing and comparing the stored digest. | custody_rules::observe_bearer_fields
    pub fn validate(&self) -> Result<(), StoreError> {
        let expiry = observe_bearer_clock(self.expires_at.map(|value| {
            value
                .duration_since(SystemTime::UNIX_EPOCH)
                .map(|expiry| (expiry.as_secs(), expiry.subsec_nanos()))
        }))?;
        observe_bearer_fields(
            &self.issuer,
            self.subject.as_str(),
            self.credential_id.as_bytes(),
            self.access_token.expose().as_bytes(),
            expiry,
        )
        .validate()?;
        let expected = Self::identity(&self.issuer, &self.subject, &self.credential_id)?;
        if !custody_identity_matches(self.id.as_bytes(), expected.as_bytes()) {
            return Err(invalid_bearer());
        }
        Ok(())
    }
}
