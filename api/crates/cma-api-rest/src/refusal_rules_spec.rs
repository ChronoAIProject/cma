verus! {

pub open spec fn deletion_status(reason: DeletionRefusal) -> u16 {
    if reason is RecoveryRequired { 409 }
    else if reason is AcknowledgementRequired { 422 }
    else if reason is RequiresOwnerSession || reason is InProgress { 403 }
    else if reason is NotFound { 404 }
    else { 503 }
}

pub open spec fn deletion_text(reason: DeletionRefusal) -> (&'static str, &'static str, &'static str) {
    match reason {
        DeletionRefusal::RecoveryRequired => ("idempotency-recovery-required", "Replay this request with the same Idempotency-Key to reconcile its durable acceptance.", "idempotency_recovery_required"),
        DeletionRefusal::Unavailable => ("account-deletion-unavailable", "Account deletion is not enabled.", "account_deletion_unavailable"),
        DeletionRefusal::AcknowledgementRequired => ("account-deletion-acknowledgement-required", "Acknowledge irreversible deletion before requesting it.", "account_deletion_acknowledgement_required"),
        DeletionRefusal::RequiresOwnerSession => ("account-deletion-requires-owner-session", "Account deletion requires a verified human owner session.", "account_deletion_requires_owner_session"),
        DeletionRefusal::NotFound => ("account-deletion-not-found", "No account deletion request exists.", "account_deletion_not_found"),
        DeletionRefusal::InProgress => ("account-deletion-in-progress", "Account deletion is in progress.", "account_deletion_in_progress"),
        _ => ("store-failed", "Account deletion state is temporarily unavailable.", "store_failed"),
    }
}

pub open spec fn deletion_refusal_rule(reason: DeletionRefusal, result: Option<Refusal>) -> bool {
    &&& (result.is_none() <==> reason is InvalidIdempotencyKey)
    &&& (result.is_some() ==> {
        let (status, slug, detail, code) = result.unwrap();
        let text = deletion_text(reason);
        &&& status == deletion_status(reason)
        &&& slug@ == text.0@
        &&& detail@ == text.1@
        &&& code@ == text.2@
    })
}

pub open spec fn funding_status(reason: FundingRefusal) -> u16 {
    if reason is Insufficient { 402 }
    else if reason is Expired || reason is BindingChanged || reason is CheckpointChanged { 409 }
    else if reason is Forbidden { 403 }
    else { 503 }
}

pub open spec fn funding_text(reason: FundingRefusal) -> (&'static str, &'static str, &'static str) {
    match reason {
        FundingRefusal::Unsupported => ("model-funding-unsupported", "Guaranteed model funding is not supported for this route. Keep the original request key and check its status before submitting again.", "model_funding_unsupported"),
        FundingRefusal::Insufficient => ("model-funding-insufficient", "Model funding is insufficient for this turn. Contact the person who manages model funding. Keep the original request key and check its status before submitting again.", "model_funding_insufficient"),
        FundingRefusal::Unavailable => ("model-funding-unavailable", "Model funding could not be verified. Check the original request status with the same key; do not submit a replacement request.", "model_funding_unavailable"),
        FundingRefusal::Expired => ("model-funding-expired", "The model funding reservation has expired. Check the original request status before requesting funding again.", "model_funding_expired"),
        FundingRefusal::BindingChanged => ("model-funding-binding-changed", "Model funding no longer matches the current selection. Check the original request status and review the selection before requesting funding again.", "model_funding_binding_changed"),
        FundingRefusal::CheckpointChanged => ("model-funding-checkpoint-conflict", "The model funding checkpoint changed. Read the original request status before taking further action.", "model_funding_checkpoint_conflict"),
        FundingRefusal::Forbidden => ("sandbox-use-forbidden", "This operation requires authority to use the caller's sandboxes.", "forbidden"),
        _ => ("model-funding-reconciliation-required", "The original model request requires reconciliation. Check its status with the same key; do not submit a replacement request.", "model_funding_reconciliation_required"),
    }
}

pub open spec fn funding_refusal_rule(reason: FundingRefusal, result: Refusal) -> bool {
    let (status, slug, detail, code) = result;
    let text = funding_text(reason);
    &&& status == funding_status(reason)
    &&& slug@ == text.0@
    &&& detail@ == text.1@
    &&& code@ == text.2@
}

pub open spec fn revocation_status(reason: RevocationRefusal) -> u16 {
    if reason is AuthorityChanged { 404 }
    else if reason is IdempotencyConflict || reason is Closing { 409 }
    else if reason is Capacity { 429 }
    else { 503 }
}

pub open spec fn revocation_text(reason: RevocationRefusal) -> (&'static str, &'static str) {
    match reason {
        RevocationRefusal::AuthorityChanged => ("resource_not_found", "Resource not found."),
        RevocationRefusal::IdempotencyConflict => ("idempotency_key_reused", "The key was used for another share command."),
        RevocationRefusal::Closing => ("resource_revocation_conflict", "Another share change is pending. Keep the original command key."),
        RevocationRefusal::Capacity => ("resource_revocation_capacity", "Revocation capacity is temporarily unavailable. Retry the same command key."),
        _ => ("resource_revocation_unavailable", "Revocation could not be confirmed. Keep the original command key and check its status or retry."),
    }
}

pub open spec fn revocation_refusal_rule(reason: RevocationRefusal, result: Refusal) -> bool {
    let (status, slug, detail, code) = result;
    let text = revocation_text(reason);
    &&& status == revocation_status(reason)
    &&& slug@ == text.0@
    &&& detail@ == text.1@
    &&& code@ == text.0@
}

}
