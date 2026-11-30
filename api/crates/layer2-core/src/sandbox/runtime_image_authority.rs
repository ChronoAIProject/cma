//! Exact image authority for an assigned Sandbox, independent of process lifetime.
use serde::{Deserialize, Serialize};

use crate::{profiles::valid_runtime_image, released_runtime::ReleasedLane};

use super::{
    Sandbox, SandboxModelError, SandboxStatus, SandboxWorkStep,
};

#[path = "runtime_image_origin.rs"]
mod runtime_image_origin;
pub use runtime_image_origin::SandboxRuntimeImageOrigin;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum RuntimeImageAuthorityOrigin {
    Managed { lane: ReleasedLane },
    UserSelected,
    ApprovedCanary,
    LegacyUnclassified,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum RuntimeImageAuthoritySource {
    Assignment { revision: u64 },
    LegacyVerification { revision: u64 },
}

impl RuntimeImageAuthoritySource {
    fn revision(self) -> u64 {
        match self {
            Self::Assignment { revision } | Self::LegacyVerification { revision } => revision,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeImageAuthority {
    image: String,
    origin: RuntimeImageAuthorityOrigin,
    source: RuntimeImageAuthoritySource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LegacyRuntimeImageReason {
    MissingEvidence,
    InvalidEvidence,
    ConflictingEvidence,
    UnsettledEffect,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuntimeImageResolution<'a> {
    Pinned(&'a RuntimeImageAuthority),
    LegacyVerified(RuntimeImageAuthority),
    Unverifiable(LegacyRuntimeImageReason),
}

impl RuntimeImageAuthority {
    pub fn image(&self) -> &str {
        &self.image
    }

    pub fn origin(&self) -> RuntimeImageAuthorityOrigin {
        self.origin
    }

    pub fn source(&self) -> RuntimeImageAuthoritySource {
        self.source
    }

    fn validate(&self, sandbox_revision: u64) -> Result<(), SandboxModelError> {
        if !valid_runtime_image(&self.image)
            || !(1..=sandbox_revision).contains(&self.source.revision())
            || matches!(self.source, RuntimeImageAuthoritySource::Assignment { revision } if revision != 1 || self.origin == RuntimeImageAuthorityOrigin::LegacyUnclassified)
        {
            return Err(invalid());
        }
        Ok(())
    }
}

impl Sandbox {
    pub fn runtime_image_authority(&self) -> Option<&RuntimeImageAuthority> {
        self.lifecycle.runtime_image_authority.as_deref()
    }

    pub fn resolve_runtime_image(&self) -> RuntimeImageResolution<'_> {
        if let Some(authority) = self.runtime_image_authority() {
            return RuntimeImageResolution::Pinned(authority);
        }
        match self.verify_legacy_runtime_image() {
            Ok(authority) => RuntimeImageResolution::LegacyVerified(authority),
            Err(reason) => RuntimeImageResolution::Unverifiable(reason),
        }
    }

    fn verify_legacy_runtime_image(
        &self,
    ) -> Result<RuntimeImageAuthority, LegacyRuntimeImageReason> {
        use LegacyRuntimeImageReason::*;

        if self.runtime.is_some() && self.lifecycle.suspended_runtime.is_some() {
            return Err(ConflictingEvidence);
        }
        if self.lifecycle.operation.is_some()
            || self.lifecycle.runtime_provision.is_some()
            || self.lifecycle.unpublished_recovery.is_some()
            || self.lifecycle.interruption.is_some()
            || self.runtime_update_request().is_some_and(|request| {
                request.started_at.is_some() && request.completed_at.is_none()
            })
        {
            return Err(UnsettledEffect);
        }
        let binding = match self.status {
            SandboxStatus::Active => self.runtime.as_ref(),
            SandboxStatus::Paused => self.lifecycle.suspended_runtime.as_deref(),
            _ => None,
        }
        .ok_or(MissingEvidence)?;
        let home = self.lifecycle.home.as_ref().ok_or(MissingEvidence)?;
        if binding.boot_id.is_none()
            || binding.provision_generation != Some(self.lifecycle.runtime_generation_high_water)
            || self.lifecycle.runtime_generation_high_water == 0
            || home.attachment().is_none()
        {
            return Err(MissingEvidence);
        }
        self.validate().map_err(|_| InvalidEvidence)?;
        let origin = match self.lifecycle.runtime_image_origin {
            Some(SandboxRuntimeImageOrigin::ManagedDesktop) => {
                RuntimeImageAuthorityOrigin::Managed {
                    lane: ReleasedLane::Agent,
                }
            }
            Some(SandboxRuntimeImageOrigin::ManagedMachine) => {
                RuntimeImageAuthorityOrigin::Managed {
                    lane: ReleasedLane::Machine,
                }
            }
            Some(SandboxRuntimeImageOrigin::UserSelected) => {
                RuntimeImageAuthorityOrigin::UserSelected
            }
            None => RuntimeImageAuthorityOrigin::LegacyUnclassified,
        };
        let revision = self.revision.checked_add(1).ok_or(InvalidEvidence)?;
        let authority = RuntimeImageAuthority {
            image: binding.runtime_version.clone(),
            origin,
            source: RuntimeImageAuthoritySource::LegacyVerification { revision },
        };
        authority.validate(revision).map_err(|_| InvalidEvidence)?;
        Ok(authority)
    }

    /// Backfill preserves the aggregate's evidence and advances only its revision.
    pub fn backfill_runtime_image_authority(&mut self) -> Result<(), SandboxModelError> {
        let RuntimeImageResolution::LegacyVerified(authority) = self.resolve_runtime_image() else {
            return Err(invalid());
        };
        self.revision = authority.source.revision();
        self.lifecycle.runtime_image_authority = Some(Box::new(authority));
        Ok(())
    }

    /// Called inside creation admission after the store verifies the selection.
    pub fn record_assigned_runtime_image(
        &mut self,
        image: String,
        origin: RuntimeImageAuthorityOrigin,
    ) -> Result<(), SandboxModelError> {
        if self.revision != 1
            || self.lifecycle.operation.is_some()
            || self.status != SandboxStatus::Provisioning
            || self.work.step != SandboxWorkStep::ProvisionRuntime
            || self
                .runtime
                .as_ref()
                .is_some_and(|binding| binding.runtime_version != image)
        {
            return Err(invalid());
        }
        let authority = RuntimeImageAuthority {
            image,
            origin,
            source: RuntimeImageAuthoritySource::Assignment {
                revision: self.revision,
            },
        };
        authority.validate(self.revision)?;
        match self.runtime_image_authority() {
            Some(existing) if existing == &authority => Ok(()),
            Some(_) => Err(invalid()),
            None => {
                self.lifecycle.runtime_image_authority = Some(Box::new(authority));
                Ok(())
            }
        }
    }

    pub(super) fn validate_runtime_image_authority(&self) -> Result<(), SandboxModelError> {
        if let Some(authority) = self.runtime_image_authority() {
            authority.validate(self.revision)?;
        }
        Ok(())
    }

    pub(super) fn preserve_runtime_image_authority(
        &self,
        next: &Sandbox,
    ) -> Result<(), SandboxModelError> {
        if self.runtime_image_authority() != next.runtime_image_authority() {
            return Err(invalid());
        }
        Ok(())
    }

    /// The caller has verified lifecycle settlement and the exact observed target.
    pub(super) fn settle_runtime_image_authority(
        &mut self,
        target: Option<&str>,
    ) -> Result<(), SandboxModelError> {
        let Some(authority) = self.lifecycle.runtime_image_authority.as_mut() else {
            return Ok(());
        };
        let observed = self
            .runtime
            .as_ref()
            .ok_or_else(invalid)?
            .runtime_version
            .as_str();
        if target.unwrap_or(authority.image()) != observed || !valid_runtime_image(observed) {
            return Err(invalid());
        }
        authority.image = observed.to_owned();
        Ok(())
    }
}

fn invalid() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.runtime_image_authority")
}

#[cfg(test)]
#[path = "runtime_image_authority_tests.rs"]
mod tests;
