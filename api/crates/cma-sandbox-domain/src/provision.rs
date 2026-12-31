use serde::{Deserialize, Serialize};

use super::SandboxModelError;

pub use crate::retirement_credential::{RetirementAuthorityVersion, RetirementCredentialRecovery};

// A stopped retirement keeps the failing step for a revision-fenced operator
// retry. A distant due time also keeps older workers from claiming the row.
pub const RETIREMENT_STOPPED: &str = "9999-12-31T23:59:59Z";

mod work_lease_record;
pub use work_lease_record::{
    apply_revive_credential_schedule, reset_sandbox_work_schedule, SandboxWorkLease,
};

/// Durable scheduling and fencing state for lifecycle work.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxWorkState {
    /// Retained after switch-off; older strict readers cannot interpret this work.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authority_protocol: Option<crate::store::work_lease::WorkAuthorityProtocol>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution: Option<crate::execution::ProvisioningExecution>,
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

    // formal: open — Prove the parked sentinel and both retained time bounds.
    pub fn is_due(&self, now: &str) -> bool {
        self.ready_at != RETIREMENT_STOPPED
            && self.ready_at.as_str() <= now
            && self
                .lease
                .as_ref()
                .is_none_or(|lease| lease.expires_at.as_str() <= now)
    }

    // formal: open — Prove refusal precedence and exact fenced successor publication.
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

    // formal: open — Prove equality of the caller holder and fence with the retained lease.
    pub fn owns(&self, holder: &str, fence: u64) -> bool {
        self.lease
            .as_ref()
            .is_some_and(|lease| lease.holder == holder && lease.fence == fence)
    }

    // formal: core — Set the supplied due time and clear attempts and the ordinary work lease. | provision::work_lease_record::reset_sandbox_work_schedule
    pub fn reset_schedule(&mut self, ready_at: String) {
        reset_sandbox_work_schedule(&mut self.ready_at, &mut self.attempts, &mut self.lease, ready_at);
    }

    pub fn settle(&mut self, ready_at: String) {
        self.retirement_credential_recovery = None;
        self.reset_schedule(ready_at);
    }

    // formal: open — Prove owner fencing, checked attempt count and exact reschedule.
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
        authority_protocol: Option<crate::store::work_lease::WorkAuthorityProtocol>,
        #[serde(default)]
        execution: Option<crate::execution::ProvisioningExecution>,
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
        state.authority_protocol = Some(crate::store::work_lease::WorkAuthorityProtocol::RenewedV1);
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
