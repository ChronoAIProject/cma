//! Identity of the credential and revocation rows kept for a Sandbox.

use layer2_core::sandbox::SandboxCredentialSource;
use layer2_core::{SandboxId, SubjectId};
use layer3_adapter::GithubCredentialRoute;
use mongodb::bson::{doc, Document};
use serde::{Deserialize, Serialize};

use super::rules::{
    credential_issuance_mint_matches, retired_credential_connection_matches,
    retired_credential_generation, retired_credential_id, retired_credential_row_matches,
    retired_credential_source_allowed, RetiredCredentialRow,
};
use super::RetiredCredentialError;
use crate::rules::lower_hex_64;

/// The issuer's check of its own key identifier.
pub type ProviderKeyCheck = fn(&str) -> bool;

// formal: core — Accept exactly 64 lowercase hexadecimal characters. | rules::lower_hex_64
pub fn valid_issuance_digest(value: &str) -> bool {
    lower_hex_64(value.as_bytes())
}

// formal: core — Accept a prefixed UUID or an issuance digest. | retired_credentials::rules::credential_issuance_mint_matches
pub fn valid_issuance_mint_id(value: &str) -> bool {
    credential_issuance_mint_matches(
        value
            .strip_prefix("mint_")
            .map(|id| uuid::Uuid::parse_str(id).is_ok()),
        valid_issuance_digest(value),
    )
}

// formal: core — Join the Sandbox and the twenty digit generation. | retired_credentials::rules::retired_credential_id
pub fn credential_id(sandbox_id: &SandboxId, generation: u64) -> String {
    retired_credential_id(sandbox_id.as_str(), &format!("{generation:020}"))
}

// formal: core — Join the Sandbox and the provider key. | retired_credentials::rules::retired_credential_id
pub fn revocation_id(sandbox_id: &SandboxId, provider_key_id: &str) -> String {
    retired_credential_id(sandbox_id.as_str(), provider_key_id)
}

// formal: no decision — Name the fields that the strict retirement reader accepts.
pub fn retirement_material_projection() -> Document {
    doc! {
        "_id": 1, "document_schema_version": 1, "sandbox_id": 1, "owner": 1,
        "generation": 1, "provider_key_id": 1, "source": 1, "github_route": 1,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetirementMaterial {
    #[serde(rename = "_id")]
    pub id: String,
    document_schema_version: i64,
    sandbox_id: String,
    owner: String,
    pub generation: i64,
    pub provider_key_id: String,
    #[serde(default)]
    source: SandboxCredentialSource,
    pub github_route: Option<GithubCredentialRoute>,
}

impl RetirementMaterial {
    // formal: core — Compare a requested connection with the service of the stored route. | retired_credentials::rules::retired_credential_connection_matches
    pub fn matches_connection(&self, expected: Option<&str>) -> bool {
        retired_credential_connection_matches(
            expected,
            self.github_route
                .as_ref()
                .map(|route| route.service_id.as_str()),
        )
    }

    // formal: core — Read the positive generation and require the exact row of this Sandbox and owner. | retired_credentials::rules::retired_credential_row_matches
    pub fn qualify(
        &self,
        sandbox: &SandboxId,
        owner: &SubjectId,
        provider_key: ProviderKeyCheck,
    ) -> Result<u64, RetiredCredentialError> {
        let generation = retired_credential_generation(self.generation)
            .ok_or(RetiredCredentialError::Custody)?;
        let row = RetiredCredentialRow {
            schema: self.document_schema_version,
            sandbox: &self.sandbox_id,
            owner: &self.owner,
            id: &self.id,
            key_valid: provider_key(&self.provider_key_id),
        };
        let route_valid = self.github_route.as_ref().map(|route| route.is_valid());
        if retired_credential_row_matches(
            &row,
            sandbox.as_str(),
            owner.as_str(),
            &credential_id(sandbox, generation),
        ) && retired_credential_source_allowed(self.source.is_managed(), route_valid)
        {
            Ok(generation)
        } else {
            Err(RetiredCredentialError::Custody)
        }
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RevocationDocument {
    #[serde(rename = "_id")]
    pub id: String,
    pub document_schema_version: i64,
    pub sandbox_id: String,
    pub owner: String,
    pub provider_key_id: String,
}

impl RevocationDocument {
    // formal: core — Require the exact revocation row of this Sandbox and owner. | retired_credentials::rules::retired_credential_row_matches
    pub fn qualifies_retirement(
        &self,
        sandbox: &SandboxId,
        owner: &SubjectId,
        provider_key: ProviderKeyCheck,
    ) -> bool {
        let row = RetiredCredentialRow {
            schema: self.document_schema_version,
            sandbox: &self.sandbox_id,
            owner: &self.owner,
            id: &self.id,
            key_valid: provider_key(&self.provider_key_id),
        };
        retired_credential_row_matches(
            &row,
            sandbox.as_str(),
            owner.as_str(),
            &revocation_id(sandbox, &self.provider_key_id),
        )
    }
}

// formal: core — Release the provider key only from a qualified revocation row. | retired_credentials::rules::retired_credential_row_matches
pub fn qualify_retirement_revocation(
    row: Document,
    sandbox: &SandboxId,
    owner: &SubjectId,
    provider_key: ProviderKeyCheck,
) -> Result<String, RetiredCredentialError> {
    let row: RevocationDocument = mongodb::bson::deserialize_from_document(row)
        .map_err(|_| RetiredCredentialError::Custody)?;
    if !row.qualifies_retirement(sandbox, owner, provider_key) {
        return Err(RetiredCredentialError::Custody);
    }
    Ok(row.provider_key_id)
}
