//! Retained runtime migration admission, profile and image authority.

use cma_runtime_wire::{
    home_request_equality::RetainedHomeRequest,
    home_volume::{HomeVolumeAttachment, HomeVolumeAuthority},
};
use cma_sandbox_contract::native_pool::CleanupRequest;
use cma_types::{SandboxId, SandboxProfileId, SubjectId};
use serde::{Deserialize, Serialize};

use crate::home::SandboxHome;
use crate::migration_window::migration_window_is_current;
use crate::profiles::SandboxProfileSnapshot;
use crate::runtime_binding::RuntimeBinding;
use crate::store::{runtime_activity::RuntimeActivityProof, SandboxStoreError};
use crate::SandboxModelError;

mod home_equality;
mod image_origin;
pub use home_equality::same_migration_home;
pub use image_origin::{runtime_image_origin_preserved, SandboxRuntimeImageOrigin};

pub struct RuntimeMigrationSourceView<'a, Request> {
    pub id: &'a SandboxId,
    pub owner: &'a SubjectId,
    pub revision: u64,
    pub profile: &'a SandboxProfileSnapshot,
    pub home: Option<&'a SandboxHome<Request>>,
    pub runtime: Option<&'a RuntimeBinding>,
    pub effective_custom_image: Option<&'a str>,
    pub managed_image: bool,
}

pub trait RuntimeMigrationSource<Request> {
    fn validate_migration_source(&self) -> Result<(), SandboxModelError>;
    fn migration_source(&self) -> RuntimeMigrationSourceView<'_, Request>;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "Request: Deserialize<'de>"))]
pub struct RuntimeMigrationIdentity<Request> {
    pub sandbox_id: SandboxId,
    pub owner: SubjectId,
    pub revision: u64,
    pub profile_id: SandboxProfileId,
    pub profile_revision: u32,
    pub profile_digest: String,
    pub home: HomeVolumeAttachment<Request>,
    pub runtime: Option<RuntimeBinding>,
    pub effective_image: String,
}

impl<Request: RetainedHomeRequest> RuntimeMigrationIdentity<Request> {
    // formal: core — Compare the two stored Home attachments through the verified rule. | migration_home_equality_rule
    pub fn matches_retained_home(&self, other: &Self) -> bool {
        same_migration_home(&self.home, &other.home)
    }
}

impl<Request: HomeVolumeAuthority + CleanupRequest + Clone> RuntimeMigrationIdentity<Request> {
    // formal: open — Prove exact identity and original effective image fallback.
    pub fn capture(
        sandbox: &impl RuntimeMigrationSource<Request>,
    ) -> Result<Self, SandboxStoreError> {
        sandbox
            .validate_migration_source()
            .map_err(|_| invalid_authority())?;
        let sandbox = sandbox.migration_source();
        Ok(Self {
            sandbox_id: sandbox.id.clone(),
            owner: sandbox.owner.clone(),
            revision: sandbox.revision,
            profile_id: sandbox.profile.id.clone(),
            profile_revision: sandbox.profile.revision,
            profile_digest: sandbox.profile.digest.clone(),
            home: sandbox
                .home
                .and_then(|home| home.attachment())
                .ok_or_else(invalid_authority)?,
            runtime: sandbox.runtime.cloned(),
            effective_image: sandbox
                .effective_custom_image
                .or_else(|| {
                    sandbox
                        .runtime
                        .map(|binding| binding.runtime_version.as_str())
                })
                .ok_or_else(invalid_authority)?
                .to_owned(),
        })
    }
}

/// A Paused admission still checks every current child, command and session.
/// Running admission additionally carries qualified, complete quiet evidence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum RuntimeMigrationClearance {
    Paused,
    Observed { proof: Box<RuntimeActivityProof> },
}

/// Retained in the same aggregate write that starts a manual image update. This is
/// permanent replay authority, not a reusable permission to start future work.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "Request: Deserialize<'de>"))]
pub struct RuntimeMigrationAdmissionBasis<Request> {
    pub authority_id: String,
    pub policy_id: String,
    pub request_key: String,
    pub identity: RuntimeMigrationIdentity<Request>,
    pub authority_issued_at_ms: i64,
    pub authority_expires_at_ms: i64,
    pub approved_target: String,
    pub source_runtime: Option<RuntimeBinding>,
    pub clearance: RuntimeMigrationClearance,
    pub admitted_at: String,
    pub previous_request_keys: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub earlier_admissions: Vec<RuntimeMigrationAdmissionBasis<Request>>,
}

impl<Request> RuntimeMigrationAdmissionBasis<Request> {
    // formal: open — Prove the Observed-only quiet-evidence obligation after migration_window_is_current.
    pub fn validate_at(&self, now_ms: i64) -> Result<(), SandboxStoreError> {
        if !migration_window_is_current(
            self.authority_issued_at_ms,
            self.authority_expires_at_ms,
            now_ms,
        ) {
            return Err(invalid_admission());
        }
        if let RuntimeMigrationClearance::Observed { proof } = &self.clearance {
            proof.validate_at(now_ms)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "Request: Deserialize<'de>"))]
pub struct SandboxCustomRuntimeOrigin<Request> {
    pub sandbox_id: SandboxId,
    pub owner: SubjectId,
    pub profile_id: SandboxProfileId,
    pub profile_revision: u32,
    pub profile_digest: String,
    pub profile_image: String,
    pub home: HomeVolumeAttachment<Request>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "Request: Deserialize<'de>"))]
pub struct SandboxCustomRuntimeMigration<Request> {
    pub request_key: String,
    pub expected_revision: u64,
    pub expected_image: String,
    pub target_image: String,
    pub origin: SandboxCustomRuntimeOrigin<Request>,
}

/// The published pin changes only with verified lifecycle publication. The last
/// request remains after completion so a lost admission ACK cannot enqueue again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "Request: Deserialize<'de>"))]
pub struct SandboxCustomRuntimeState<Request> {
    pub effective_image: String,
    pub migration: SandboxCustomRuntimeMigration<Request>,
    pub source_generation: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admission_basis: Option<Box<RuntimeMigrationAdmissionBasis<Request>>>,
}

impl<Request: RetainedHomeRequest> SandboxCustomRuntimeOrigin<Request> {
    // formal: core — Compare the two stored Home attachments through the verified rule. | migration_home_equality_rule
    pub fn matches_retained_home(&self, other: &Self) -> bool {
        same_migration_home(&self.home, &other.home)
    }
}

impl<Request: HomeVolumeAuthority + CleanupRequest + Clone> SandboxCustomRuntimeOrigin<Request> {
    // formal: open — Prove managed-image refusal and the exact pinned source.
    pub fn capture(
        sandbox: &impl RuntimeMigrationSource<Request>,
    ) -> Result<Self, SandboxModelError> {
        sandbox.validate_migration_source()?;
        let source = sandbox.migration_source();
        if source.managed_image {
            return Err(invalid());
        }
        let origin = Self {
            sandbox_id: source.id.clone(),
            owner: source.owner.clone(),
            profile_id: source.profile.id.clone(),
            profile_revision: source.profile.revision,
            profile_digest: source.profile.digest.clone(),
            profile_image: source
                .profile
                .content
                .runtime_image
                .clone()
                .ok_or_else(invalid)?,
            home: source
                .home
                .and_then(|home| home.attachment())
                .ok_or_else(invalid)?,
        };
        origin.validate_for(sandbox)?;
        Ok(origin)
    }
}

impl<Request: HomeVolumeAuthority + CleanupRequest + Clone> SandboxCustomRuntimeOrigin<Request> {
    // formal: open — Prove exact image family and original Home and Sandbox authority.
    pub fn validate_for(
        &self,
        sandbox: &impl RuntimeMigrationSource<Request>,
    ) -> Result<(), SandboxModelError> {
        let sandbox = sandbox.migration_source();
        let home = sandbox.home.ok_or_else(invalid)?;
        let claim = home.native_claim().ok_or_else(invalid)?;
        let authority = self
            .home
            .receipt
            .native_authority
            .as_ref()
            .ok_or_else(invalid)?;
        self.home.request.validate().map_err(|_| invalid())?;
        self.home
            .receipt
            .validate_for(&self.home.request)
            .map_err(|_| invalid())?;
        if &self.sandbox_id != sandbox.id
            || &self.owner != sandbox.owner
            || self.profile_id != sandbox.profile.id
            || self.profile_revision != sandbox.profile.revision
            || self.profile_digest != sandbox.profile.digest
            || Some(self.profile_image.as_str()) != sandbox.profile.content.runtime_image.as_deref()
            || repository(&self.profile_image).is_none()
            || self.home.request.sandbox_id != sandbox.id.as_str()
            || !self.home.request.policy.is_native_vct()
            || home.request != self.home.request
            || home.receipt.as_ref() != Some(&self.home.receipt)
            || claim != &authority.claim
        {
            return Err(invalid());
        }
        Ok(())
    }
}

impl<Request: HomeVolumeAuthority + CleanupRequest + Clone> SandboxCustomRuntimeMigration<Request> {
    // formal: open — Prove exact image family and original Home and Sandbox authority.
    pub fn validate_for(
        &self,
        sandbox: &impl RuntimeMigrationSource<Request>,
    ) -> Result<(), SandboxModelError> {
        self.origin.validate_for(sandbox)?;
        if self.request_key.trim().is_empty()
            || self.request_key.len() > 256
            || self.request_key.chars().any(char::is_control)
            || self.expected_revision == 0
            || self.expected_revision > sandbox.migration_source().revision
            || repository(&self.expected_image) != repository(&self.origin.profile_image)
            || repository(&self.target_image) != repository(&self.origin.profile_image)
        {
            return Err(invalid());
        }
        Ok(())
    }
}

// formal: open — Prove qualified digest-only repository extraction.
fn repository(image: &str) -> Option<&str> {
    if image.len() > 512 || !crate::profiles::valid_runtime_image(image) {
        return None;
    }
    let (repository, _) = image.rsplit_once("@sha256:")?;
    // Digests identify the artifact; a tag must not redefine the family. Ports
    // remain legal in the registry component, but tags in the last one do not.
    (!repository.rsplit('/').next()?.contains(':')).then_some(repository)
}

fn invalid_authority() -> SandboxStoreError {
    SandboxStoreError::InvalidTransaction("runtime migration authority is invalid")
}

fn invalid_admission() -> SandboxStoreError {
    SandboxStoreError::InvalidTransaction("custom runtime admission is invalid")
}

fn invalid() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.custom_runtime")
}
