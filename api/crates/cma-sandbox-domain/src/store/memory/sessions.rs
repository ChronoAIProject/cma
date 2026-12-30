use cma_types::{seconds_from_rfc3339, SandboxId};

use super::MemoryState;
use crate::status::SandboxStatus;
use crate::store::SandboxStoreError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sessions_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const INVALID_SESSION_REQUEST: &str = "sandbox session request is invalid";
#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_SESSION_ID_BYTES: usize = 128;

impl<Request> MemoryState<Request> {
    pub fn open_sandbox_session(
        &mut self,
        sandbox_id: &SandboxId,
        session_id: &str,
        lease_expires_at: &str,
        status: Option<SandboxStatus>,
    ) -> Result<(), SandboxStoreError> {
        // formal: blocked — BTreeMap insertion follows the request and open checks. | session_dimensions_rule, session_lease_rule, session_open_rule
        validate(sandbox_id, session_id, lease_expires_at)?;
        let key = (sandbox_id.clone(), session_id.to_owned());
        check_session_open(status, self.sandbox_sessions.contains_key(&key))?;
        self.sandbox_sessions
            .insert(key, lease_expires_at.to_owned());
        Ok(())
    }

    pub fn renew_sandbox_session(
        &mut self,
        sandbox_id: &SandboxId,
        session_id: &str,
        lease_expires_at: &str,
    ) -> Result<(), SandboxStoreError> {
        // formal: blocked — BTreeMap::get_mut supplies the existing lease after request validation. | session_dimensions_rule, session_lease_rule
        validate(sandbox_id, session_id, lease_expires_at)?;
        let lease = self
            .sandbox_sessions
            .get_mut(&(sandbox_id.clone(), session_id.to_owned()))
            .ok_or(SandboxStoreError::NotFound)?;
        *lease = lease_expires_at.to_owned();
        Ok(())
    }

    pub fn close_sandbox_session(
        &mut self,
        sandbox_id: &SandboxId,
        session_id: &str,
    ) -> Result<(), SandboxStoreError> {
        // formal: blocked — Remove the entry through BTreeMap after the proved dimensions check. | session_dimensions_rule
        check_session_dimensions(sandbox_id.as_str(), session_id)?;
        self.sandbox_sessions
            .remove(&(sandbox_id.clone(), session_id.to_owned()));
        Ok(())
    }

    /// Maintenance previews observe the session map without pruning its retained entries.
    // formal: blocked — The RFC3339 parser and BTreeMap supply the observed time and lease rows. | session_observation_rule, session_maintenance_rule
    pub fn observe_open_sandbox_session(
        &self,
        sandbox_id: &SandboxId,
        observed_at: &str,
    ) -> Result<bool, SandboxStoreError> {
        let observed = check_session_observation(seconds_from_rfc3339(observed_at))?;
        Ok(self.sandbox_sessions.iter().any(|((stored, _), expires_at)| {
            session_blocks_maintenance(
                sandbox_id.as_str(),
                stored.as_str(),
                seconds_from_rfc3339(expires_at),
                observed,
            )
        }))
    }

    pub fn has_open_sandbox_session(
        &mut self,
        sandbox_id: &SandboxId,
        observed_at: &str,
    ) -> Result<bool, SandboxStoreError> {
        // formal: blocked — RFC3339 conversion and BTreeMap iteration use the proved observation and expiry checks. | session_observation_rule, session_expiry_rule
        let observed = check_session_observation(seconds_from_rfc3339(observed_at))?;
        self.sandbox_sessions.retain(|_, expires_at| {
            session_survives_observation(seconds_from_rfc3339(expires_at), observed)
        });
        Ok(self
            .sandbox_sessions
            .iter()
            .any(|((id, _), _)| id == sandbox_id))
    }
}

/// Require nonblank IDs and a session ID of at most 128 UTF-8 bytes.
#[allow(
    clippy::needless_as_bytes,
    reason = "Use Verus's byte-slice length specification"
)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures session_dimensions_rule(sandbox_id, session_id, result)))]
pub fn check_session_dimensions(
    sandbox_id: &str,
    session_id: &str,
) -> Result<(), SandboxStoreError> {
    if !sandbox_id.chars().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == !scalar.is_whitespace()))]
        |scalar: char| !scalar.is_whitespace(),
    ) || !session_id.chars().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == !scalar.is_whitespace()))]
        |scalar: char| !scalar.is_whitespace(),
    ) || session_id.as_bytes().len() > MAX_SESSION_ID_BYTES
    {
        return Err(SandboxStoreError::InvalidTransaction(INVALID_SESSION_REQUEST));
    }
    Ok(())
}

// formal: blocked — RFC3339 parsing supplies the absolute lease time. | session_dimensions_rule, session_lease_rule
fn validate(
    sandbox_id: &SandboxId,
    session_id: &str,
    lease_expires_at: &str,
) -> Result<(), SandboxStoreError> {
    check_session_dimensions(sandbox_id.as_str(), session_id)?;
    check_session_lease(seconds_from_rfc3339(lease_expires_at))
}

/// Opening and renewing require a parseable expiry, even when it is in the past.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures session_lease_rule(expiry, result)))]
pub fn check_session_lease(expiry: Option<u64>) -> Result<(), SandboxStoreError> {
    if expiry.is_none() {
        return Err(SandboxStoreError::InvalidTransaction(INVALID_SESSION_REQUEST));
    }
    Ok(())
}

/// A missing Sandbox wins over a conflict. Only Active can add a fresh key.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures session_open_rule(status, occupied, result)))]
pub fn check_session_open(
    status: Option<SandboxStatus>,
    occupied: bool,
) -> Result<(), SandboxStoreError> {
    match status {
        None => Err(SandboxStoreError::NotFound),
        Some(SandboxStatus::Active) if !occupied => Ok(()),
        Some(_) => Err(SandboxStoreError::Conflict),
    }
}

/// An invalid observation never prunes leases.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures session_observation_rule(observed, result)))]
pub fn check_session_observation(observed: Option<u64>) -> Result<u64, SandboxStoreError> {
    observed.ok_or(SandboxStoreError::InvalidTransaction(
        "sandbox session observation is invalid",
    ))
}

/// An invalid lease or one at or before the observation is expired.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures session_expiry_rule(expiry, observed, result)))]
pub fn session_survives_observation(expiry: Option<u64>, observed: u64) -> bool {
    match expiry {
        Some(expires) => expires > observed,
        None => false,
    }
}

/// Only a live lease of this Sandbox blocks its maintenance.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures session_maintenance_rule(sandbox, stored, expiry, observed, result)))]
pub fn session_blocks_maintenance(
    sandbox: &str,
    stored: &str,
    expiry: Option<u64>,
    observed: u64,
) -> bool {
    stored == sandbox && session_survives_observation(expiry, observed)
}
