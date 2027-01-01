//! Qualify an owner reauthorization for a parked credential debt.

use cma_auth::SecretValue;
use layer2_core::sandbox::{RetirementAuthorityVersion, RetirementCredentialRecovery, Sandbox};

use crate::outbox_credential_rules::{
    credential_grant, credential_grant_baseline, GrantBaseline, GrantDisposition,
};

#[derive(Debug, Clone, Copy)]
pub struct ReauthorizationReadError;

/// Reads restricted to the original debt and its current owner custody.
#[async_trait::async_trait]
pub trait ReauthorizationPort: Sync {
    async fn owner_sandbox(&self) -> Result<Option<Sandbox>, ReauthorizationReadError>;

    async fn retirement_token(
        &self,
        sandbox: &Sandbox,
    ) -> Result<Option<SecretValue>, ReauthorizationReadError>;

    async fn retirement_authority(
        &self,
        sandbox: &Sandbox,
        token: &SecretValue,
    ) -> Result<Option<RetirementAuthorityVersion>, ReauthorizationReadError>;
}

pub enum Qualified {
    /// The recovered token's verified authority is the recorded admission.
    Send(SecretValue),
    /// Record this qualified authority under the live claim, then release it.
    Readmit(RetirementAuthorityVersion),
    /// No sealed original grant proves a baseline: no automatic replacement.
    Original,
}

#[derive(Debug, PartialEq, Eq)]
pub enum QualificationFailure {
    ReauthorizationRequired,
    Unavailable,
}

// formal: blocked — Await the original MongoDB Sandbox, owner token and authority reads through the async port. credential_grant_baseline and credential_grant choose the route before the canonical Layer 2 recovery validator. | outbox_credential::reauthorization_reads_exact_custody_in_order
pub async fn qualify(
    port: &impl ReauthorizationPort,
    sealed: Option<RetirementAuthorityVersion>,
    admitted: Option<RetirementAuthorityVersion>,
) -> Result<Qualified, QualificationFailure> {
    use QualificationFailure::{ReauthorizationRequired, Unavailable};

    let GrantBaseline::Inspect(baseline) = credential_grant_baseline(sealed) else {
        return Ok(Qualified::Original);
    };
    let sandbox = port
        .owner_sandbox()
        .await
        .map_err(|ReauthorizationReadError| Unavailable)?
        .ok_or(ReauthorizationRequired)?;
    let token = port
        .retirement_token(&sandbox)
        .await
        .map_err(|ReauthorizationReadError| Unavailable)?
        .ok_or(ReauthorizationRequired)?;
    let observed = port
        .retirement_authority(&sandbox, &token)
        .await
        .map_err(|ReauthorizationReadError| Unavailable)?
        .ok_or(ReauthorizationRequired)?;

    let recovery = RetirementCredentialRecovery {
        newer_than_ms: baseline.granted_at_ms,
        expected_scope: baseline.scope,
        previous_token_generation: baseline.token_generation,
        authorization_updated: false,
        admitted,
    };
    let readmit = match credential_grant(baseline.into(), admitted.map(Into::into), observed.into())
    {
        GrantDisposition::Send => return Ok(Qualified::Send(token)),
        GrantDisposition::Hold => return Err(ReauthorizationRequired),
        GrantDisposition::CheckReplacement => {
            recovery.replacement_admission(observed).map(|_| observed)
        }
        GrantDisposition::CheckInitial => recovery.admits(observed).then_some(observed),
    };
    readmit
        .map(Qualified::Readmit)
        .ok_or(ReauthorizationRequired)
}
