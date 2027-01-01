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
    // formal: core — Check the request, then ask whether the Sandbox takes this new session. | store::memory::sessions::check_session_open
    pub fn open_sandbox_session(
        &mut self,
        sandbox_id: &SandboxId,
        session_id: &str,
        lease_expires_at: &str,
        status: Option<SandboxStatus>,
    ) -> Result<(), SandboxStoreError> {
        validate(sandbox_id, session_id, lease_expires_at)?;
        let key = (sandbox_id.clone(), session_id.to_owned());
        check_session_open(status, self.sandbox_sessions.contains_key(&key))?;
        self.sandbox_sessions
            .insert(key, lease_expires_at.to_owned());
        Ok(())
    }

    // formal: core — Check the request, then ask whether the session is stored before its lease is replaced. | store::memory::sessions::check_session_stored
    pub fn renew_sandbox_session(
        &mut self,
        sandbox_id: &SandboxId,
        session_id: &str,
        lease_expires_at: &str,
    ) -> Result<(), SandboxStoreError> {
        validate(sandbox_id, session_id, lease_expires_at)?;
        let key = (sandbox_id.clone(), session_id.to_owned());
        check_session_stored(self.sandbox_sessions.contains_key(&key))?;
        self.sandbox_sessions
            .insert(key, lease_expires_at.to_owned());
        Ok(())
    }

    // formal: core — Check both names, then remove the entry. | store::memory::sessions::check_session_dimensions
    pub fn close_sandbox_session(
        &mut self,
        sandbox_id: &SandboxId,
        session_id: &str,
    ) -> Result<(), SandboxStoreError> {
        check_session_dimensions(sandbox_id.as_str(), session_id)?;
        self.sandbox_sessions
            .remove(&(sandbox_id.clone(), session_id.to_owned()));
        Ok(())
    }

    /// Maintenance previews observe the session map without pruning its retained entries.
    // formal: no decision — Read the time, then look for a live session.
    pub fn observe_open_sandbox_session(
        &self,
        sandbox_id: &SandboxId,
        observed_at: &str,
    ) -> Result<bool, SandboxStoreError> {
        let observed = observed_second(observed_at)?;
        Ok(self.has_live_session(sandbox_id, observed))
    }

    // formal: no decision — Read the time, drop the expired sessions, then look for a live one.
    pub fn has_open_sandbox_session(
        &mut self,
        sandbox_id: &SandboxId,
        observed_at: &str,
    ) -> Result<bool, SandboxStoreError> {
        let observed = observed_second(observed_at)?;
        self.drop_expired_sessions(observed);
        Ok(self.has_live_session(sandbox_id, observed))
    }

    // formal: core — Pass the parsed lease of each session. | store::memory::sessions::session_survives_observation
    fn drop_expired_sessions(&mut self, observed: u64) {
        self.sandbox_sessions.retain(|_, expires_at| {
            session_survives_observation(seconds_from_rfc3339(expires_at), observed)
        });
    }

    // formal: core — Pass the Sandbox and the parsed lease of each session. | store::memory::sessions::session_blocks_maintenance
    fn has_live_session(&self, sandbox_id: &SandboxId, observed: u64) -> bool {
        let mut sessions = self.sandbox_sessions.iter();
        sessions.any(|((stored, _), expires_at)| {
            let expiry = seconds_from_rfc3339(expires_at);
            session_blocks_maintenance(sandbox_id.as_str(), stored.as_str(), expiry, observed)
        })
    }
}

// formal: core — Pass the parsed time. | store::memory::sessions::check_session_observation
fn observed_second(observed_at: &str) -> Result<u64, SandboxStoreError> {
    check_session_observation(seconds_from_rfc3339(observed_at))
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

// formal: no decision — Check both names, then the parsed lease time.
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

// Rule — Only a stored session is renewed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures session_stored_rule(stored, result)))]
pub fn check_session_stored(stored: bool) -> Result<(), SandboxStoreError> {
    if stored {
        Ok(())
    } else {
        Err(SandboxStoreError::NotFound)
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
