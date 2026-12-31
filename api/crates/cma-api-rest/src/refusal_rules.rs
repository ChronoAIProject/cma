//! Stable problem metadata for deletion, funding, and access revocation.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("refusal_rules_spec.rs");

// HTTP status codes: RFC 9110 §15, https://www.rfc-editor.org/rfc/rfc9110.html#section-15
// Too Many Requests (429): RFC 6585 §4, https://www.rfc-editor.org/rfc/rfc6585.html#section-4
pub type Refusal = (u16, &'static str, &'static str, &'static str);

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeletionRefusal {
    RecoveryRequired,
    Unavailable,
    AcknowledgementRequired,
    RequiresOwnerSession,
    NotFound,
    InProgress,
    InvalidIdempotencyKey,
    Invalid,
    Conflict,
    Store,
    StaleFence,
}

/// Preserve the original typed account deletion refusal and its public detail.
/// Invalid operation keys use the common idempotency problem projection.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deletion_refusal_rule(reason, result)))]
pub fn deletion_refusal(reason: DeletionRefusal) -> Option<Refusal> {
    use DeletionRefusal::*;
    Some(match reason {
        RecoveryRequired => (409, "idempotency-recovery-required", "Replay this request with the same Idempotency-Key to reconcile its durable acceptance.", "idempotency_recovery_required"),
        Unavailable => (503, "account-deletion-unavailable", "Account deletion is not enabled.", "account_deletion_unavailable"),
        AcknowledgementRequired => (422, "account-deletion-acknowledgement-required", "Acknowledge irreversible deletion before requesting it.", "account_deletion_acknowledgement_required"),
        RequiresOwnerSession => (403, "account-deletion-requires-owner-session", "Account deletion requires a verified human owner session.", "account_deletion_requires_owner_session"),
        NotFound => (404, "account-deletion-not-found", "No account deletion request exists.", "account_deletion_not_found"),
        InProgress => (403, "account-deletion-in-progress", "Account deletion is in progress.", "account_deletion_in_progress"),
        InvalidIdempotencyKey => return None,
        Invalid | Conflict | Store | StaleFence => (503, "store-failed", "Account deletion state is temporarily unavailable.", "store_failed"),
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FundingRefusal {
    Unsupported,
    Insufficient,
    Unavailable,
    Expired,
    BindingChanged,
    CheckpointChanged,
    NoReservation,
    ReconciliationRequired,
    Forbidden,
}

/// The funding problem preserves the precise refusal, including the guidance
/// needed to recover the original request without submitting a replacement.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_refusal_rule(reason, result)))]
pub fn funding_refusal(reason: FundingRefusal) -> Refusal {
    use FundingRefusal::*;
    match reason {
        Unsupported => (
            503,
            "model-funding-unsupported",
            "Guaranteed model funding is not supported for this route. Keep the original request key and check its status before submitting again.",
            "model_funding_unsupported",
        ),
        Insufficient => (
            402,
            "model-funding-insufficient",
            "Model funding is insufficient for this turn. Contact the person who manages model funding. Keep the original request key and check its status before submitting again.",
            "model_funding_insufficient",
        ),
        Unavailable => (
            503,
            "model-funding-unavailable",
            "Model funding could not be verified. Check the original request status with the same key; do not submit a replacement request.",
            "model_funding_unavailable",
        ),
        Expired => (
            409,
            "model-funding-expired",
            "The model funding reservation has expired. Check the original request status before requesting funding again.",
            "model_funding_expired",
        ),
        BindingChanged => (
            409,
            "model-funding-binding-changed",
            "Model funding no longer matches the current selection. Check the original request status and review the selection before requesting funding again.",
            "model_funding_binding_changed",
        ),
        CheckpointChanged => (
            409,
            "model-funding-checkpoint-conflict",
            "The model funding checkpoint changed. Read the original request status before taking further action.",
            "model_funding_checkpoint_conflict",
        ),
        NoReservation | ReconciliationRequired => (
            503,
            "model-funding-reconciliation-required",
            "The original model request requires reconciliation. Check its status with the same key; do not submit a replacement request.",
            "model_funding_reconciliation_required",
        ),
        Forbidden => (
            403,
            "sandbox-use-forbidden",
            "This operation requires authority to use the caller's sandboxes.",
            "forbidden",
        ),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevocationRefusal {
    AuthorityChanged,
    IdempotencyConflict,
    Closing,
    Capacity,
    Disabled,
    EvidenceMismatch,
    Corrupt,
    Unknown,
    Unavailable,
    Protocol,
}

/// Account access revocation keeps a retry on the original command key when
/// effects are unconfirmed and hides the resource when authority has changed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revocation_refusal_rule(reason, result)))]
pub fn revocation_refusal(reason: RevocationRefusal) -> Refusal {
    use RevocationRefusal::*;
    let (status, code, detail) = match reason {
        AuthorityChanged => (404, "resource_not_found", "Resource not found."),
        IdempotencyConflict => (409, "idempotency_key_reused", "The key was used for another share command."),
        Closing => (409, "resource_revocation_conflict", "Another share change is pending. Keep the original command key."),
        Capacity => (429, "resource_revocation_capacity", "Revocation capacity is temporarily unavailable. Retry the same command key."),
        Disabled | EvidenceMismatch | Corrupt | Unknown | Unavailable | Protocol => (503, "resource_revocation_unavailable", "Revocation could not be confirmed. Keep the original command key and check its status or retry."),
    };
    (status, code, detail, code)
}
