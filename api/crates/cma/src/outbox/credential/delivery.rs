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

// Order before DELETE: sealed_debt_waits_between_renewals_on_unreadable_access_and_on_claim_loss.
// formal: blocked — Await the owner first, then execute access_retirement::retirement through the final claim check. | sealed_debt_rechecks_the_claim_after_delete
pub(crate) async fn deliver_with_schedule(
    effects: Option<&crate::outbox::worker::CredentialEffects>,
    store: &crate::store::outbox_debts::OutboxDebtStore,
    row: &DebtCandidate,
    targets: &[CredentialTarget],
    current: &(dyn Fn() -> bool + Send + Sync),
    schedule: QuiescenceSchedule,
) -> Result<AttemptResult, CredentialFailure> {
    use cma_auth::access_retirement::{retirement, Action, Observation, OwnerAttempt, Scope};
    let original = deliver_with_owner(effects, store, row, targets, current, schedule).await;
    let owner = match &original {
        Ok(AttemptResult::Hold { error }) => OwnerAttempt::Hold {
            reauthorization: *error == AttemptError::ReauthorizationRequired,
        },
        Err(CredentialFailure::Retry(error)) => OwnerAttempt::Retry {
            reauthorization: *error == AttemptError::ReauthorizationRequired,
        },
        _ => OwnerAttempt::Other,
    };
    let configured = effects.is_some_and(|e| e.issuer.has_retirement_client());
    if retirement(Observation::Begin { owner, configured }) != Action::CheckSeal {
        return original;
    }
    let effects = effects.expect("checking the seal requires a configured client");
    let Some((issuer, id)) = row
        .credential_issuance_authority
        .as_ref()
        .and_then(|authority| authority.retirement_key(row, targets))
    else {
        return original;
    };
    if retirement(Observation::BeforeParent { claim: current() }) == Action::LostClaim {
        return Err(CredentialFailure::CustodyLost);
    }
    let parent = store.owner_sandbox(row).await.ok().flatten();
    if retirement(Observation::Parent {
        present: parent.is_some(),
    }) == Action::Keep
    {
        return original;
    }
    let parent = parent.expect("the parent was read");
    let configured_issuer = effects.issuer.provider_identity();
    let access = effects.grants.retirement_access(&row.owner_id).await;
    match retirement(Observation::Debt {
        expected: Scope {
            owner: row.owner_id.as_str(),
            sandbox: &row.sandbox_id,
            issuer: &configured_issuer,
        },
        actual: Scope {
            owner: parent.owner.as_str(),
            sandbox: parent.id.as_str(),
            issuer,
        },
        retiring: parent.allows_retirement_credential_recovery(),
        id,
        access,
        claim: current(),
    }) {
        Action::EndKey => {}
        Action::LostClaim => return Err(CredentialFailure::CustodyLost),
        Action::Retry => return Err(CredentialFailure::Retry(AttemptError::Unavailable)),
        Action::Keep => return original,
        _ => unreachable!("invalid sealed debt action"),
    }
    let ended = effects.issuer.end_client_key(id).await;
    match retirement(Observation::AfterDelete {
        claim: current(),
        ended,
    }) {
        Action::LostClaim => Err(CredentialFailure::CustodyLost),
        Action::Keep => original,
        Action::Settle => Ok(AttemptResult::Settled {
            evidence_id: digest(&("client_key_ended", &row.debt_key, issuer, id, targets))?,
        }),
        _ => unreachable!("invalid post-DELETE action"),
    }
}
