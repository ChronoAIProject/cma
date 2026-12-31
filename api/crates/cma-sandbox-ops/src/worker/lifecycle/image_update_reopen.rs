//! Admit the exact credential authority for the target or rollback reopen.

use cma_operation_runner::receiver::{receiver_claim_context_matches, ReceiverClaim};
use cma_sandbox_domain::lease::ActiveOpLease;

use super::image_update_admission::{ImageUpdateLeg, ImageUpdateRefusal};
use super::reopen_rules::{reopen_attempt_policy, ReopenAttempt, ReopenOperation};
use crate::credential_material::CredentialCustodyError;
use crate::rules::original_boot_present;
use crate::worker::credential_rules::managed_delivery_valid;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("image_update_reopen_spec.rs");

// Rule — Publish a reopen receipt only from its target or rollback image leg.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures image_reopen_publication_rule(leg, attempt, allowed)))]
pub fn image_reopen_publication_allowed(leg: ImageUpdateLeg, attempt: ReopenAttempt) -> bool {
    matches!(
        (attempt, leg),
        (ReopenAttempt::UpdateTarget, ImageUpdateLeg::Target)
            | (
                ReopenAttempt::UpdateRollback { .. },
                ImageUpdateLeg::Rollback
            )
    )
}

// Rule — Image publication keeps the exact admitted lease identity with either observed expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures image_reopen_publication_lease_rule(admitted, observed, matches)))]
pub fn image_reopen_publication_lease_matches(
    admitted: &ActiveOpLease,
    observed: &ActiveOpLease,
) -> bool {
    observed.renews(admitted) || admitted.renews(observed)
}

// Rule — Publish only for the same Sandbox, attempt, resource, quiescence target and numbered lease identity, independent of expiry and receiver epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures image_reopen_publication_claim_rule(admitted, observed, matched)))]
pub fn image_reopen_publication_claim_matches(
    admitted: ReceiverClaim<'_>,
    observed: ReceiverClaim<'_>,
) -> bool {
    receiver_claim_context_matches(admitted, observed)
        && image_reopen_publication_lease_matches(admitted.lease, observed.lease)
}

// Rule — A publication clock sample represents the exact unsigned milliseconds since the Unix epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_reopen_publication_millis_rule(now, result)))]
pub fn image_reopen_publication_millis(now: i64) -> Option<u64> {
    if now >= 0 {
        Some(now as u64)
    } else {
        None
    }
}

// Rule — Only a publication without rollback evidence finishes the target update.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_reopen_target_succeeded_rule(rollback, result)))]
pub fn image_reopen_target_succeeded<Rollback>(rollback: &Option<Rollback>) -> bool {
    rollback.is_none()
}

// Rule — Carry the exact conversation when the admitted Agent has a recorded conversation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_reopen_conversation_rule(conversation, result)))]
pub fn image_reopen_conversation(conversation: Option<&str>) -> Result<&str, ImageUpdateRefusal> {
    match conversation {
        Some(original) => Ok(original),
        None => Err(ImageUpdateRefusal::Fatal),
    }
}

// Rule — Image reopen can use the exact current credential only when no generation is pending.
#[cfg_attr(verus_keep_ghost, verus_spec(authority => ensures image_reopen_authority_rule(current, pending, authority)))]
pub fn image_reopen_authority<T>(current: Option<T>, pending: bool) -> Option<T> {
    if pending {
        None
    } else {
        current
    }
}

// Rule — Use the exact returned image credential. Retry an unavailable custody read after one second; missing, duplicate and corrupt reads are fatal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures image_reopen_custody_material_rule(observed, result)))]
pub fn image_reopen_custody_material<T>(
    observed: Result<Option<T>, CredentialCustodyError>,
) -> Result<T, ImageUpdateRefusal> {
    match observed {
        Ok(Some(material)) => Ok(material),
        Err(CredentialCustodyError::Unavailable(_)) => {
            Err(ImageUpdateRefusal::RetryAfterSeconds(1))
        }
        Ok(None) | Err(CredentialCustodyError::Duplicate | CredentialCustodyError::Corrupt(_)) => {
            Err(ImageUpdateRefusal::Fatal)
        }
    }
}

// Rule — Reopen only the admitted target or rollback leg. Managed credentials must expire after the selected deadline at second precision.
#[cfg_attr(verus_keep_ghost, verus_spec(deadline => ensures image_reopen_deadline_rule(attempt, operation_deadline_ms, managed, expires, deadline)))]
pub fn image_reopen_deadline(
    attempt: ReopenAttempt,
    operation_deadline_ms: i64,
    managed: bool,
    expires: Option<u64>,
) -> Option<i64> {
    let (operation, _, deadline) = reopen_attempt_policy(attempt, operation_deadline_ms);
    if !matches!(operation, ReopenOperation::Update) {
        return None;
    }
    if managed && (deadline < 0 || !managed_delivery_valid(deadline as u64 / 1_000, expires, 0)) {
        return None;
    }
    Some(deadline)
}

// Rule — Reopen only with the returned live lease that still renews the participants' exact custody.
#[cfg_attr(verus_keep_ghost, verus_spec(lease => ensures image_reopen_live_custody_rule(earlier, observed, sampled_ms, lease)))]
pub fn image_reopen_live_custody(
    earlier: &ActiveOpLease,
    observed: Option<ActiveOpLease>,
    sampled_ms: i64,
) -> Option<ActiveOpLease> {
    let lease = observed?;
    if lease.renews(earlier) && sampled_ms < lease.observe().until_ms {
        Some(lease)
    } else {
        None
    }
}

// Rule — Bind the upgraded receiver only after installation and restore are ready on a boot distinct from the recorded one.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures image_update_boot_ready_rule(previous, observed, installed, restore_pending, admitted)))]
pub fn image_update_boot_ready(
    previous: Option<&str>,
    observed: &str,
    installed: bool,
    restore_pending: bool,
) -> bool {
    if !installed || restore_pending {
        return false;
    }
    match previous {
        Some(previous) => !original_boot_present(previous, observed),
        None => true,
    }
}
