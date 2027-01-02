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
// formal: blocked — Try the owner first, read the sealed parent and access, then check the claim around DELETE. | async, MongoDB and HTTP | Decided by access_retirement::retirement and cma-sandbox-domain sandbox_operation::operation_owns_work and covered_retirement_key_rule. | composition::outbox::retirement_tests::readmission::sealed_debt_rechecks_the_claim_after_delete
pub(crate) async fn deliver_with_schedule(
    effects: Option<&crate::outbox::worker::CredentialEffects>,
    store: &crate::store::outbox_debts::OutboxDebtStore,
    row: &DebtCandidate,
    targets: &[CredentialTarget],
    current: &(dyn Fn() -> bool + Send + Sync),
    schedule: QuiescenceSchedule,
) -> Result<AttemptResult, CredentialFailure> {
    use cma_auth::access_retirement::{
        retirement, Action, Observation, OwnerAttempt, Recovery, Scope,
    };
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
    let effects = match (
        retirement(Observation::Begin { owner, configured }),
        effects,
    ) {
        (Action::CheckSeal, Some(effects)) => effects,
        (Action::Keep, _) => return original,
        _ => return Err(CredentialFailure::Retry(AttemptError::Unavailable)),
    };
    let Some((issuer, id)) = row
        .credential_issuance_authority
        .as_ref()
        .and_then(|authority| authority.retirement_key(row, targets))
    else {
        return original;
    };
    match retirement(Observation::BeforeParent { claim: current() }) {
        Action::ReadParent => {}
        Action::LostClaim => return Err(CredentialFailure::CustodyLost),
        _ => return Err(CredentialFailure::Retry(AttemptError::Unavailable)),
    }
    let parent = store.owner_sandbox(row).await.ok().flatten();
    let parent = match (
        retirement(Observation::Parent {
            present: parent.is_some(),
        }),
        parent,
    ) {
        (Action::ReadAccess, Some(parent)) => parent,
        (Action::Keep, _) => return original,
        _ => return Err(CredentialFailure::Retry(AttemptError::Unavailable)),
    };
    let configured_issuer = effects.issuer.provider_identity();
    let access = effects.grants.retirement_access(&row.owner_id).await;
    match retirement(Observation::Debt {
        owner,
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
        recovery: Recovery {
            retiring: parent.status == layer2_core::sandbox::SandboxStatus::Retiring,
            owns_work: parent.in_flight_operation().is_some(),
            managed: parent.credential.source.is_managed(),
        },
        id,
        access,
        claim: current(),
    }) {
        Action::EndKey => {}
        Action::LostClaim => return Err(CredentialFailure::CustodyLost),
        Action::Keep => return original,
        _ => return Err(CredentialFailure::Retry(AttemptError::Unavailable)),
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
        _ => Err(CredentialFailure::Retry(AttemptError::Unavailable)),
    }
}
