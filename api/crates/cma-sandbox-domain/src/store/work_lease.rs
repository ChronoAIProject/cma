//! Ordinary work authority is independent of an operation's execution timeout.

use std::time::{Duration, SystemTime};

use super::SandboxStoreError;
use crate::provision::SandboxWorkState;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

pub mod rules;
use rules::{
    checked_work_lease_remaining, checked_work_renewal_second, select_renewed_work_authority,
    work_lease_grant_millis, work_renewal_uses_request,
};

/// A retained reader/writer floor, independent of deployment feature switches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum WorkAuthorityProtocol {
    #[serde(rename = "renewed_v1")]
    RenewedV1,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const WORK_LEASE_SECONDS: u64 = 15;
pub const WORK_RENEW_SECONDS: u64 = 3;

/// Remaining authority measured by the store at the renewal write. Callers
/// start this duration at their monotonic request start, never at response time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkLeaseGrant {
    pub expires_at: String,
    pub valid_for: Duration,
}

impl WorkLeaseGrant {
    // formal: core — Admit parsed expiry and the supported millisecond range before building the grant. | store::work_lease::rules::work_lease_grant_millis
    pub fn new(expires_at: String, remaining_millis: i64) -> Result<Self, SandboxStoreError> {
        let millis = work_lease_grant_millis(
            cma_types::seconds_from_rfc3339(&expires_at),
            remaining_millis,
        )
        .ok_or(SandboxStoreError::Conflict)?;
        Ok(Self {
            expires_at,
            valid_for: Duration::from_millis(millis),
        })
    }

    #[doc(hidden)]
    // formal: core — Convert the difference of both parsed timestamps before constructing the grant. | store::work_lease::rules::checked_work_lease_remaining
    pub fn at(expires_at: String, now: &str) -> Result<Self, SandboxStoreError> {
        let remaining = checked_work_lease_remaining(
            cma_types::seconds_from_rfc3339(&expires_at),
            cma_types::seconds_from_rfc3339(now),
        )
        .ok_or(SandboxStoreError::Conflict)?;
        Self::new(expires_at, remaining)
    }
}

impl SandboxWorkState {
    /// Select the protocol from the same work snapshot used by the claim CAS.
    // formal: core — Select and retain the protocol before a renewed deadline can refuse. | store::work_lease::rules::select_renewed_work_authority
    pub fn claim_expiry(
        &mut self,
        renewable: bool,
        now: &str,
        requested_until: String,
    ) -> Result<String, SandboxStoreError> {
        if select_renewed_work_authority(
            renewable,
            &mut self.authority_protocol,
            WorkAuthorityProtocol::RenewedV1,
        ) {
            renewal_deadline(now, &requested_until)
        } else {
            Ok(requested_until)
        }
    }
}

#[doc(hidden)]
// formal: core — Check the parsed request and clock cap before formatting, then return the earlier expiry. | store::work_lease::rules::checked_work_renewal_second
pub fn renewal_deadline(now: &str, requested_until: &str) -> Result<String, SandboxStoreError> {
    let seconds = checked_work_renewal_second(
        now.as_bytes(),
        requested_until.as_bytes(),
        cma_types::seconds_from_rfc3339(requested_until),
        || cma_types::seconds_from_rfc3339(now),
    )
    .ok_or(SandboxStoreError::Conflict)?;
    let until = SystemTime::UNIX_EPOCH
        .checked_add(Duration::from_secs(seconds))
        .ok_or(SandboxStoreError::Conflict)?;
    let cap = cma_types::rfc3339_at(until);
    Ok(if work_renewal_uses_request(&cap, requested_until) {
        requested_until.to_owned()
    } else {
        cap
    })
}
