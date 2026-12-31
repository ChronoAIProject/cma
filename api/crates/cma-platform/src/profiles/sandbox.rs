pub use cma_sandbox_contract::provider_selection::AgentProvider;
use serde::{Deserialize, Serialize};

use crate::ids::{SandboxProfileId, SubjectId};

use super::common::{validate_metadata, ProfileError, ProfileVisibility, SandboxProfileRef};
use super::content_digest;
use super::validation::validate_internal_visibility;
use super::{PublicValueScanError, PublicValueScanner};

pub use cma_sandbox_domain::profiles::sandbox::{
    EnvironmentVariable, ModelAccess, ProfileCapacityBounds, SandboxProfileContent,
    SandboxProfileRevision, SandboxProfileSnapshot,
};

/// Platform scanner policy applied to a retained Sandbox profile.
#[async_trait::async_trait]
pub trait SandboxProfilePublicValues {
    async fn validate_public_values(
        &self,
        scanner: &dyn PublicValueScanner,
    ) -> Result<(), ProfileError>;
}

#[async_trait::async_trait]
impl SandboxProfilePublicValues for SandboxProfileContent {
    async fn validate_public_values(
        &self,
        scanner: &dyn PublicValueScanner,
    ) -> Result<(), ProfileError> {
        match scanner.scan(&self.environment_variables).await {
            Ok(()) => Ok(()),
            Err(PublicValueScanError::Secret { variable })
                if self
                    .environment_variables
                    .iter()
                    .any(|value| value.name == variable) =>
            {
                Err(ProfileError::environment_secret(&variable))
            }
            Err(_) => Err(ProfileError::new(
                "public_value_scanner_unavailable",
                "environment_variables",
            )),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxProfile {
    /// Immutable service-owned snapshot, excluded from profile management.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub internal: bool,
    #[serde(default)]
    pub availability: super::SandboxProfileAvailability,
    pub id: SandboxProfileId,
    pub owner: SubjectId,
    pub name: String,
    pub description: String,
    pub visibility: ProfileVisibility,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forked_from: Option<SandboxProfileRef>,
    #[serde(default)]
    pub uses_count: u64,
    pub draft: SandboxProfileContent,
    pub draft_version: u64,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retired_at: Option<String>,
}

impl SandboxProfile {
    pub fn validate(&self, bounds: ProfileCapacityBounds) -> Result<(), ProfileError> {
        self.availability.validate(self.visibility)?;
        validate_internal_visibility(self.internal, self.visibility)?;
        validate_metadata(&self.name, &self.description)?;
        self.draft.validate(bounds)?;
        Ok(())
    }

    pub async fn publish(
        &self,
        revision: u32,
        published_at: String,
        bounds: ProfileCapacityBounds,
        scanner: &dyn PublicValueScanner,
    ) -> Result<SandboxProfileRevision, ProfileError> {
        self.validate(bounds)?;
        if self.visibility == ProfileVisibility::Public {
            self.draft.validate_public_values(scanner).await?;
        }
        Ok(SandboxProfileRevision {
            profile_id: self.id.clone(),
            revision,
            digest: content_digest(&self.draft)?,
            content: self.draft.clone(),
            published_at,
        })
    }
}
