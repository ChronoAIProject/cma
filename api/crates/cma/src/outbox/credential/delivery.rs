//! Resolve each claimed debt with the owner's grant first.
use super::*;

pub(crate) async fn deliver(
    effects: Option<&crate::outbox::worker::CredentialEffects>,
    store: &crate::store::outbox_debts::OutboxDebtStore,
    row: &DebtCandidate,
    targets: &[CredentialTarget],
    current: &(dyn Fn() -> bool + Send + Sync),
) -> Result<AttemptResult, CredentialFailure> {
    deliver_with_schedule(
        effects,
        store,
        row,
        targets,
        current,
        QuiescenceSchedule::default(),
    )
    .await
}

async fn deliver_with_owner(
    effects: Option<&crate::outbox::worker::CredentialEffects>,
    store: &crate::store::outbox_debts::OutboxDebtStore,
    row: &DebtCandidate,
    targets: &[CredentialTarget],
    current: &(dyn Fn() -> bool + Send + Sync),
    schedule: QuiescenceSchedule,
) -> Result<AttemptResult, CredentialFailure> {
    use CredentialFailure::{Permanent, Retry};

    if targets.is_empty() {
        return Err(Permanent(AttemptError::InvalidPayload));
    }
    let effects = effects.ok_or(Retry(AttemptError::Unavailable))?;
    let hold = AttemptResult::Hold {
        error: AttemptError::ReauthorizationRequired,
    };
    if row.reauthorization_parked && !effects.reauthorization_recovery {
        return Ok(hold);
    }
    let gated = row.reauthorization_parked || row.reauthorization_admission.is_some();
    let qualified = if gated && effects.reauthorization_recovery {
        match reauthorization::qualify(effects.grants.as_ref(), store, row).await? {
            reauthorization::Qualified::Readmit(admission) => {
                return Ok(AttemptResult::Readmit { admission })
            }
            reauthorization::Qualified::Send(token) => Some(token),
            reauthorization::Qualified::Original => None,
        }
    } else {
        None
    };
    deliver_targets(
        effects,
        DeliverContext {
            owner_id: &row.owner_id,
            mint_quiescence_anchor_ms: row.mint_quiescence_anchor_ms,
            schedule,
            authority: row.credential_issuance_authority.as_ref(),
            targets,
            qualified: qualified.as_ref(),
        },
        |target_digest| row.effect_key("revoke", target_digest),
        current,
        store,
    )
    .await
}

// formal: core — Authorize only the sealed issuer and key under a live claim for the same retiring parent. | person_access::app_may_end_key
pub(crate) async fn deliver_with_schedule(
    effects: Option<&crate::outbox::worker::CredentialEffects>,
    store: &crate::store::outbox_debts::OutboxDebtStore,
    row: &DebtCandidate,
    targets: &[CredentialTarget],
    current: &(dyn Fn() -> bool + Send + Sync),
    schedule: QuiescenceSchedule,
) -> Result<AttemptResult, CredentialFailure> {
    use cma_auth::person_access::{app_may_end_key, StoredAccess};
    let original = deliver_with_owner(effects, store, row, targets, current, schedule).await;
    let approval_needed = matches!(
        original,
        Ok(AttemptResult::Hold {
            error: AttemptError::ReauthorizationRequired
        }) | Err(CredentialFailure::Retry(
            AttemptError::ReauthorizationRequired
        ))
    );
    if !approval_needed {
        return original;
    }
    let Some(effects) = effects.filter(|e| e.issuer.has_retirement_client()) else {
        return original;
    };
    let Some((issuer, id)) = row
        .credential_issuance_authority
        .as_ref()
        .and_then(|authority| authority.retirement_key(row, targets))
    else {
        return original;
    };
    if !current() {
        return Err(CredentialFailure::CustodyLost);
    }
    let Ok(Some(parent)) = store.owner_sandbox(row).await else {
        return original;
    };
    let parent_covers = parent.allows_retirement_credential_recovery()
        && parent.owner == row.owner_id
        && parent.id.as_str() == row.sandbox_id;
    let same_issuer = issuer == effects.issuer.provider_identity();
    let key_named = valid_provider_key_id(id);
    let access = effects.grants.retirement_access(&row.owner_id).await;
    let claim_held = current();
    if !app_may_end_key(
        approval_needed,
        key_named,
        same_issuer,
        parent_covers,
        claim_held,
        access,
    ) {
        if !claim_held {
            return Err(CredentialFailure::CustodyLost);
        }
        if matches!(access, None | Some(StoredAccess::Working)) {
            return Err(CredentialFailure::Retry(AttemptError::Unavailable));
        }
        return original;
    }
    let ended = effects.issuer.end_client_key(id).await;
    if !current() {
        return Err(CredentialFailure::CustodyLost);
    }
    if !ended {
        return original;
    }
    Ok(AttemptResult::Settled {
        evidence_id: digest(&("client_key_ended", &row.debt_key, issuer, id, targets))?,
    })
}
