//! Owner reauthorization for a parked credential debt. A recovered token sends
//! only when its verified authority equals the debt's recorded admission. A
//! newer qualified grant replaces the admission without sending, so a
//! successor claim re-reads and qualifies it; anything else leaves the debt
//! parked with no provider effect.

use cma_sandbox_ops::outbox_credential_rules::{credential_grant, GrantDisposition};
use layer2_core::sandbox::{RetirementAuthorityVersion, RetirementCredentialRecovery};

use super::CredentialFailure;
use crate::{
    auth::persistence::SecretValue,
    sandbox::OwnerTokenSource,
    store::outbox_debts::{AttemptError, DebtCandidate, OutboxDebtStore},
};

pub(super) enum Qualified {
    /// The recovered token's verified authority is the recorded admission.
    Send(SecretValue),
    /// Record this qualified authority under the live claim, then release it.
    Readmit(RetirementAuthorityVersion),
    /// No sealed original grant proves a baseline: no automatic replacement.
    Original,
}

pub(super) async fn qualify(
    grants: &dyn OwnerTokenSource,
    store: &OutboxDebtStore,
    row: &DebtCandidate,
) -> Result<Qualified, CredentialFailure> {
    let parked = || CredentialFailure::Retry(AttemptError::ReauthorizationRequired);
    let unavailable = |_| CredentialFailure::Retry(AttemptError::Unavailable);
    let Some(baseline) = row.sealed_grant else {
        return Ok(Qualified::Original);
    };
    let sandbox = store
        .owner_sandbox(row)
        .await
        .map_err(|_| CredentialFailure::Retry(AttemptError::Unavailable))?
        .ok_or_else(parked)?;
    let token = grants
        .retirement_token(&sandbox)
        .await
        .map_err(|_| CredentialFailure::Retry(AttemptError::Unavailable))?
        .ok_or_else(parked)?;
    let observed = grants
        .retirement_authority_version(&sandbox, &token)
        .await
        .map_err(unavailable)?
        .ok_or_else(parked)?
        .version;
    let exact_scope = observed.scope == baseline.scope;
    let recovery = RetirementCredentialRecovery {
        newer_than_ms: baseline.granted_at_ms,
        expected_scope: baseline.scope,
        previous_token_generation: baseline.token_generation,
        authorization_updated: false,
        admitted: row.reauthorization_admission,
    };
    let exact = row.reauthorization_admission == Some(observed);
    let replacement = exact_scope
        && row.reauthorization_admission.is_some()
        && !exact
        && recovery.replacement_admission(observed).is_some();
    let initial =
        exact_scope && row.reauthorization_admission.is_none() && recovery.admits(observed);
    match credential_grant(
        exact_scope,
        row.reauthorization_admission.is_some(),
        exact,
        replacement,
        initial,
    ) {
        GrantDisposition::Send => Ok(Qualified::Send(token)),
        GrantDisposition::Readmit => Ok(Qualified::Readmit(observed)),
        GrantDisposition::Hold => Err(parked()),
    }
}
