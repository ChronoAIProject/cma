use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use super::SandboxModelError;
use work_schedule::{
    claim_sandbox_work, reset_sandbox_work, retry_sandbox_work, sandbox_work_due, sandbox_work_owns,
    settle_sandbox_work,
};

pub use crate::retirement_credential::{RetirementAuthorityVersion, RetirementCredentialRecovery};

// A stopped retirement keeps the failing step for a revision-fenced operator
// retry. A distant due time also keeps older workers from claiming the row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RETIREMENT_STOPPED: &str = "9999-12-31T23:59:59Z";

mod work_lease_record;
pub mod work_schedule;
pub use work_lease_record::SandboxWorkLease;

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
    // formal: no decision — Carry the requested ready time and initialize the fixed empty schedule.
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

    // formal: core — Check the parked sentinel and both retained schedule times. | provision::work_schedule::sandbox_work_due
    pub fn is_due(&self, now: &str) -> bool {
        sandbox_work_due(&self.ready_at, &self.lease, now)
    }

    // formal: core — Check admission and publish the exact fenced lease on success. | provision::work_schedule::claim_sandbox_work
    pub fn claim(
        &mut self,
        holder: String,
        now: &str,
        expires_at: String,
    ) -> Result<u64, SandboxModelError> {
        claim_sandbox_work(
            &self.ready_at,
            &mut self.lease,
            &mut self.next_fence,
            holder,
            now,
            expires_at,
        )
    }

    // formal: core — Match the holder and fence against the actual retained lease. | provision::work_schedule::sandbox_work_owns
    pub fn owns(&self, holder: &str, fence: u64) -> bool {
        sandbox_work_owns(&self.lease, holder, fence)
    }

    // formal: core — Reset only the scheduling fields while carrying the exact ready time. | provision::work_schedule::reset_sandbox_work
    pub fn reset_schedule(&mut self, ready_at: String) {
        reset_sandbox_work(&mut self.ready_at, &mut self.attempts, &mut self.lease, ready_at);
    }

    // formal: core — Clear retirement recovery and reset the schedule at the supplied time. | provision::work_schedule::settle_sandbox_work
    pub fn settle(&mut self, ready_at: String) {
        settle_sandbox_work(
            &mut self.retirement_credential_recovery,
            &mut self.ready_at,
            &mut self.attempts,
            &mut self.lease,
            ready_at,
        );
    }

    // formal: core — Refuse stale ownership before overflow and release the lease when rescheduling. | provision::work_schedule::retry_sandbox_work
    pub fn retry(
        &mut self,
        holder: &str,
        fence: u64,
        ready_at: String,
    ) -> Result<(), SandboxModelError> {
        retry_sandbox_work(
            &mut self.lease,
            &mut self.attempts,
            &mut self.ready_at,
            holder,
            fence,
            ready_at,
        )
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
