use cma_sandbox_domain::sandbox_credential_validation::{
    retirement_credential_admission, RecordedRetirementRecovery, RetirementCredential,
};
use serde::{Deserialize, Serialize};

use super::SandboxModelError;

// A stopped retirement keeps the failing step for a revision-fenced operator
// retry. A distant due time also keeps older workers from claiming the row.
pub(crate) const RETIREMENT_STOPPED: &str = "9999-12-31T23:59:59Z";

/// Finite ownership of one lifecycle step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxWorkLease {
    pub holder: String,
    pub fence: u64,
    pub expires_at: String,
}

/// Provider-verified version of the owner authority used to revoke an exact key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetirementAuthorityVersion {
    pub grant: [u8; 16],
    pub scope: [u8; 32],
    pub granted_at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_generation: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetirementCredentialRecovery {
    pub newer_than_ms: u64,
    pub expected_scope: [u8; 32],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_token_generation: Option<u64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub authorization_updated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admitted: Option<RetirementAuthorityVersion>,
}

impl RetirementCredentialRecovery {
    /// Replace a saved admission only with independently verified current authority.
    /// Legacy admissions carry the full consent digest in place of the required scope.
    pub fn replacement_admission(self, authority: RetirementAuthorityVersion) -> Option<Self> {
        let previous = self.admitted?;
        let generation = authority.token_generation?;
        if let Some(old_generation) = previous.token_generation {
            let same_consent = authority.granted_at_ms == previous.granted_at_ms
                && authority.grant == previous.grant;
            let newer_consent = authority.granted_at_ms > previous.granted_at_ms;
            if authority.scope != previous.scope
                || generation < old_generation
                || !(newer_consent || (same_consent && generation > old_generation))
            {
                return None;
            }
        } else if authority.granted_at_ms <= previous.granted_at_ms {
            return None;
        }
        let replacement = Self {
            newer_than_ms: previous.granted_at_ms,
            expected_scope: authority.scope,
            previous_token_generation: previous.token_generation,
            authorization_updated: false,
            admitted: Some(authority),
        };
        replacement.admits(authority).then_some(replacement)
    }

    pub fn admits(&self, authority: RetirementAuthorityVersion) -> bool {
        retirement_credential_admission(
            self.newer_than_ms,
            &self.expected_scope,
            self.previous_token_generation,
            self.authorization_updated,
            authority.observe(),
        )
    }

    // formal: no decision — Carry the original retained recovery fields and optional admitted authority.
    pub(super) fn observe(&self) -> RecordedRetirementRecovery<'_> {
        RecordedRetirementRecovery {
            newer_than_ms: self.newer_than_ms,
            expected_scope: &self.expected_scope,
            previous_generation: self.previous_token_generation,
            authorization_updated: self.authorization_updated,
            admitted: self
                .admitted
                .as_ref()
                .map(RetirementAuthorityVersion::observe),
        }
    }
}

impl RetirementAuthorityVersion {
    // formal: no decision — Carry the recorded grant time, scope and generation.
    fn observe(&self) -> RetirementCredential<'_> {
        RetirementCredential {
            granted_at_ms: self.granted_at_ms,
            scope: &self.scope,
            generation: self.token_generation,
        }
    }
}

/// Durable scheduling and fencing state for lifecycle work.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxWorkState {
    /// Retained after switch-off; older strict readers cannot interpret this work.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authority_protocol: Option<super::store::WorkAuthorityProtocol>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution: Option<super::ProvisioningExecution>,
    /// A warm-pool installation proof carried through the owner claim. The
    /// worker consumes it only after a fresh runtime inspection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prepared_installation_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retirement_credential_recovery: Option<RetirementCredentialRecovery>,
    pub ready_at: String,
    pub next_fence: u64,
    pub attempts: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease: Option<SandboxWorkLease>,
}

impl SandboxWorkState {
    /// Initialize scheduling metadata for a record with separate operation authority.
    pub fn settled(ready_at: String) -> Self {
        Self {
            authority_protocol: None,
            execution: None,
            prepared_installation_digest: None,
            retirement_credential_recovery: None,
            ready_at,
            next_fence: 1,
            attempts: 0,
            lease: None,
        }
    }

    pub fn is_due(&self, now: &str) -> bool {
        self.ready_at != RETIREMENT_STOPPED
            && self.ready_at.as_str() <= now
            && self
                .lease
                .as_ref()
                .is_none_or(|lease| lease.expires_at.as_str() <= now)
    }

    pub fn claim(
        &mut self,
        holder: String,
        now: &str,
        expires_at: String,
    ) -> Result<u64, SandboxModelError> {
        if holder.trim().is_empty() || expires_at.as_str() <= now || !self.is_due(now) {
            return Err(SandboxModelError::invalid_value("sandbox.work.lease"));
        }
        let fence = self.next_fence;
        self.next_fence = fence
            .checked_add(1)
            .ok_or_else(|| SandboxModelError::invalid_value("sandbox.work.next_fence"))?;
        self.lease = Some(SandboxWorkLease {
            holder,
            fence,
            expires_at,
        });
        Ok(fence)
    }

    pub fn owns(&self, holder: &str, fence: u64) -> bool {
        self.lease
            .as_ref()
            .is_some_and(|lease| lease.holder == holder && lease.fence == fence)
    }

    pub fn reset_schedule(&mut self, ready_at: String) {
        self.ready_at = ready_at;
        self.attempts = 0;
        self.lease = None;
    }

    pub fn settle(&mut self, ready_at: String) {
        self.retirement_credential_recovery = None;
        self.reset_schedule(ready_at);
    }

    pub fn retry(
        &mut self,
        holder: &str,
        fence: u64,
        ready_at: String,
    ) -> Result<(), SandboxModelError> {
        if !self.owns(holder, fence) {
            return Err(SandboxModelError::invalid_value("sandbox.work.fence"));
        }
        self.attempts = self
            .attempts
            .checked_add(1)
            .ok_or_else(|| SandboxModelError::invalid_value("sandbox.work.attempts"))?;
        self.ready_at = ready_at;
        self.lease = None;
        Ok(())
    }

    fn stop_retirement(&mut self, holder: &str, fence: u64) -> Result<(), SandboxModelError> {
        if !self.owns(holder, fence) {
            return Err(SandboxModelError::invalid_value("sandbox.work.retirement"));
        }
        self.attempts = self.attempts.saturating_add(1);
        self.lease = None;
        self.ready_at = RETIREMENT_STOPPED.into();
        Ok(())
    }
}

impl super::Sandbox {
    pub fn stop_retirement_work(
        &mut self,
        holder: &str,
        fence: u64,
    ) -> Result<(), SandboxModelError> {
        if self.status != super::SandboxStatus::Retiring || self.in_flight_operation().is_none() {
            return Err(SandboxModelError::invalid_value("sandbox.work.retirement"));
        }
        self.work.stop_retirement(holder, fence)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[allow(dead_code)]
    #[derive(Debug, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct LegacySandboxWorkState {
        #[serde(default)]
        authority_protocol: Option<super::super::store::WorkAuthorityProtocol>,
        #[serde(default)]
        execution: Option<super::super::ProvisioningExecution>,
        step: serde_json::Value,
        ready_at: String,
        next_fence: u64,
        attempts: u32,
        #[serde(default)]
        lease: Option<SandboxWorkLease>,
    }

    #[test]
    fn prepared_proof_is_rejected_by_the_legacy_strict_reader() {
        let mut state = SandboxWorkState::settled("now".into());
        state.authority_protocol = Some(super::super::store::WorkAuthorityProtocol::RenewedV1);
        let legacy_step = serde_json::json!({ "kind": "provision_runtime" });
        let mut predecessor = serde_json::to_value(&state).unwrap();
        predecessor["step"] = legacy_step.clone();
        assert!(serde_json::from_value::<LegacySandboxWorkState>(predecessor).is_ok());

        state.prepared_installation_digest = Some("a".repeat(64));
        let mut encoded = serde_json::to_value(state).unwrap();
        encoded["step"] = legacy_step;
        assert!(serde_json::from_value::<LegacySandboxWorkState>(encoded).is_err());
    }
}

#[cfg(test)]
mod retirement_authority_tests {
    use super::*;

    #[test]
    fn retirement_authority_requires_a_strictly_newer_same_scope_grant() {
        let recovery = RetirementCredentialRecovery {
            newer_than_ms: 42,
            expected_scope: [1; 32],
            previous_token_generation: None,
            authorization_updated: false,
            admitted: None,
        };
        let version = RetirementAuthorityVersion {
            grant: [1; 16],
            scope: [1; 32],
            granted_at_ms: 43,
            token_generation: None,
        };
        assert!(recovery.admits(version));
        assert!(!recovery.admits(RetirementAuthorityVersion {
            granted_at_ms: 42,
            ..version
        }));
        assert!(!recovery.admits(RetirementAuthorityVersion {
            scope: [2; 32],
            ..version
        }));
    }

    #[test]
    fn retirement_authority_accepts_fresh_token_for_unchanged_consent() {
        let recovery = RetirementCredentialRecovery {
            newer_than_ms: 42,
            expected_scope: [1; 32],
            previous_token_generation: Some(3),
            authorization_updated: false,
            admitted: None,
        };
        let version = RetirementAuthorityVersion {
            grant: [1; 16],
            scope: [1; 32],
            granted_at_ms: 42,
            token_generation: Some(4),
        };
        assert!(recovery.admits(version));
        assert!(!recovery.admits(RetirementAuthorityVersion {
            token_generation: Some(3),
            ..version
        }));
        assert!(!recovery.admits(RetirementAuthorityVersion {
            scope: [2; 32],
            ..version
        }));
        let updated = RetirementCredentialRecovery {
            authorization_updated: true,
            ..recovery
        };
        assert!(!updated.admits(RetirementAuthorityVersion {
            token_generation: Some(2),
            ..version
        }));
    }
}
