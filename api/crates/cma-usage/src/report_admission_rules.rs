use crate::{
    diagnostic_bindings_rules::diagnostic_revision,
    report_snapshot::report_snapshot_retired,
    report_view_admission_rules::{view_cutoff, view_poll_prefix, view_queue_room},
    sandbox_metrics::{MetricsError, Result, FINALIZATION_DELAY_SECONDS, REPORT_TTL_SECONDS},
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("report_admission_rules_spec.rs");

/// Coalesce requests for the same scope and query within one UTC minute.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admission_minute_rule(at, result)))]
pub fn admission_minute(at: u64) -> u64 {
    at / 60
}

/// A failed prior admission returns unavailable even when it has since expired.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    reuse_admission_rule(failed, state, expires_at, at, result)
))]
pub fn reuse_admission(failed: bool, state: Option<&str>, expires_at: u64, at: u64) -> Result<()> {
    if failed {
        return Err(MetricsError::Unavailable);
    }
    if expires_at <= at || report_snapshot_retired(state) {
        return Err(MetricsError::Expired);
    }
    Ok(())
}

/// Test a single reservation against the original signed remaining capacity.
/// Also record whether a checked build would overflow the signed subtraction.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    admission_reservation_rule(held, ceiling, requested, result)
))]
pub fn admission_reservation(held: i64, ceiling: i64, requested: i64) -> (bool, bool) {
    let remaining = ceiling as i128 - requested as i128;
    if remaining > i64::MAX as i128 {
        (held as i128 <= remaining - 18_446_744_073_709_551_616, true)
    } else if remaining < i64::MIN as i128 {
        (held as i128 <= remaining + 18_446_744_073_709_551_616, true)
    } else {
        (held as i128 <= remaining, false)
    }
}

/// Queue capacity is exclusive. Both byte ceilings are inclusive.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    admission_capacity_rule(global, tenant, global_limit, tenant_limit, requested, queued, queue_limit, result)
))]
pub fn admission_capacity(
    global: i64,
    tenant: i64,
    global_limit: i64,
    tenant_limit: i64,
    requested: i64,
    queued: u64,
    queue_limit: u64,
) -> (Result<()>, bool) {
    let (global_room, global_overflow) = admission_reservation(global, global_limit, requested);
    if !global_room {
        return (Err(MetricsError::Busy), global_overflow);
    }
    let (tenant_room, tenant_overflow) = admission_reservation(tenant, tenant_limit, requested);
    let result = if tenant_room && view_queue_room(queued, queue_limit) {
        Ok(())
    } else {
        Err(MetricsError::Busy)
    };
    (result, global_overflow || tenant_overflow)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReportReplacement<'a> {
    pub id: &'a str,
    pub hash: &'a str,
    pub generation: i64,
    pub state: &'a str,
    pub expires: i64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    report_replacement_rule(id, hash, generation, state, expires, &result)
))]
pub fn report_replacement<'a>(
    id: &'a str,
    hash: &'a str,
    generation: i64,
    state: &'a str,
    expires: i64,
) -> ReportReplacement<'a> {
    ReportReplacement {
        id,
        hash,
        generation,
        state,
        expires,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PendingReport<'a> {
    pub hash: &'a str,
    pub principal: &'a str,
    pub admin: bool,
    pub prefix: &'static str,
    pub cutoff: u64,
    pub expires: u64,
    pub expiry_overflow: bool,
    pub created_storage: i64,
    pub expires_storage: i64,
    pub reserved_bytes: i64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    pending_report_rule(hash, principal, admin, at, reservation, &result)
))]
pub fn pending_report<'a>(
    hash: &'a str,
    principal: &'a str,
    admin: bool,
    at: u64,
    reservation: i64,
) -> PendingReport<'a> {
    let expiry = at as u128 + REPORT_TTL_SECONDS as u128;
    let expires = if expiry > u64::MAX as u128 {
        (expiry - 18_446_744_073_709_551_616_u128) as u64
    } else {
        expiry as u64
    };
    PendingReport {
        hash,
        principal,
        admin,
        prefix: view_poll_prefix(admin),
        cutoff: view_cutoff(at, FINALIZATION_DELAY_SECONDS),
        expires,
        expiry_overflow: expiry > u64::MAX as u128,
        created_storage: diagnostic_revision(at),
        expires_storage: diagnostic_revision(expires),
        reserved_bytes: reservation,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    admission_notice_rule(queued, held, reservation, result)
))]
pub fn admission_notice(queued: u64, held: i64, reservation: i64) -> (u64, i64, bool) {
    let bytes = held as i128 + reservation as i128;
    let (bytes, byte_overflow) = if bytes < i64::MIN as i128 {
        ((bytes + 18_446_744_073_709_551_616_i128) as i64, true)
    } else if bytes > i64::MAX as i128 {
        ((bytes - 18_446_744_073_709_551_616_i128) as i64, true)
    } else {
        (bytes as i64, false)
    };
    match queued.checked_add(1) {
        Some(count) => (count, bytes, byte_overflow),
        None => (0, bytes, true),
    }
}
