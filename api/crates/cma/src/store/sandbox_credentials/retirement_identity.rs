use super::*;
use crate::store::outbox_debts::WriterError;
use layer2_core::sandbox::SandboxCredentialSource;
use layer3_adapter::GithubCredentialRoute;

// formal: blocked — Check the stored issuance digest. | cross-crate call | cma-auth proves retirement_custody::issuance_digest. CMA passes the original bytes. | store::sandbox_credentials::tests::issuance_identity_keeps_the_uuid_and_digest_formats
pub(in crate::store) fn valid_issuance_digest(value: &str) -> bool {
    cma_auth::retirement_custody::issuance_digest(value.as_bytes())
}

// formal: blocked — Check the stored mint identity. | cross-crate call | cma-auth proves retirement_custody::issuance_mint_id. CMA passes the original bytes and parses a UUID only on the requested suffix. | store::sandbox_credentials::tests::issuance_identity_keeps_the_uuid_and_digest_formats
pub(in crate::store) fn valid_issuance_mint_id(value: &str) -> bool {
    cma_auth::retirement_custody::issuance_mint_id(value.as_bytes(), |id| {
        uuid::Uuid::try_parse_ascii(id).is_ok()
    })
}

pub(super) fn invalid_retired_custody() -> WriterError {
    WriterError::Invalid("retired credential custody authority")
}

pub(in crate::store) fn retirement_material_projection() -> Document {
    doc! {
        "_id": 1, "document_schema_version": 1, "sandbox_id": 1, "owner": 1,
        "generation": 1, "provider_key_id": 1, "source": 1, "github_route": 1,
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::store) struct RetirementMaterial {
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
    pub(in crate::store) fn matches_connection(&self, expected: Option<&str>) -> bool {
        expected.is_none_or(|id| {
            self.github_route
                .as_ref()
                .is_some_and(|route| route.service_id == id)
        })
    }

    pub(in crate::store) fn qualify(
        &self,
        sandbox: &SandboxId,
        owner: &SubjectId,
    ) -> Result<u64, WriterError> {
        let generation = u64::try_from(self.generation).map_err(|_| invalid_retired_custody())?;
        if self.document_schema_version != DOCUMENT_SCHEMA_VERSION
            || self.sandbox_id != sandbox.as_str()
            || self.owner != owner.as_str()
            || generation == 0
            || self.id != credential_id(sandbox, generation)
            || !self.source.is_managed()
            || !valid_provider_key_id(&self.provider_key_id)
            || self
                .github_route
                .as_ref()
                .is_some_and(|route| !route.is_valid())
        {
            return Err(invalid_retired_custody());
        }
        Ok(generation)
    }
}

impl RevocationDocument {
    pub(super) fn qualifies_retirement(&self, sandbox: &SandboxId, owner: &SubjectId) -> bool {
        self.document_schema_version == DOCUMENT_SCHEMA_VERSION
            && self.sandbox_id == sandbox.as_str()
            && self.owner == owner.as_str()
            && self.id == revocation_id(sandbox, &self.provider_key_id)
            && valid_provider_key_id(&self.provider_key_id)
    }
}

pub(in crate::store) fn qualify_retirement_revocation(
    row: Document,
    sandbox: &SandboxId,
    owner: &SubjectId,
) -> Result<String, WriterError> {
    let row: RevocationDocument =
        mongodb::bson::deserialize_from_document(row).map_err(|_| invalid_retired_custody())?;
    if !row.qualifies_retirement(sandbox, owner) {
        return Err(invalid_retired_custody());
    }
    Ok(row.provider_key_id)
}
