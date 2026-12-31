//! Reconcile the original custody write before revoking a rejected Sandbox credential.

use std::future::Future;

use cma_auth::auth::keys::{KeyIssuerError, ProviderKeyListingError};
use layer2_core::SandboxId;

use crate::credential_material::{
    CredentialCustodyError, CredentialError, CredentialIssuance, CredentialMaterial,
};
use crate::credential_material_rules::{
    mint_readback_route, mint_write_disposition, rejected_mint_refusal, rejected_mint_retry,
    MintReadbackRoute, MintWriteDisposition, RejectedMintRefusal,
};

// formal: core — Follow the original custody write and read observations before any durable revocation handoff or provider call. | credential_material_rules::mint_readback_route
pub async fn reconcile_mint_result<RevokeResult, InspectResult>(
    intent: &CredentialIssuance,
    material: CredentialMaterial,
    accepted: Result<bool, CredentialCustodyError>,
    read: impl AsyncFnOnce(&SandboxId, u64) -> Result<Option<CredentialMaterial>, CredentialError>,
    retain_revocation: impl AsyncFnOnce(
        &CredentialIssuance,
        &CredentialMaterial,
    ) -> Result<(), CredentialCustodyError>,
    revoke: impl Fn(String) -> RevokeResult,
    inspect: impl Fn(String) -> InspectResult,
) -> Result<CredentialMaterial, CredentialError>
where
    RevokeResult: Future<Output = Result<(), KeyIssuerError>>,
    InspectResult: Future<Output = Result<bool, ProviderKeyListingError>>,
{
    let disposition = mint_write_disposition(&accepted);
    if matches!(disposition, MintWriteDisposition::Written) {
        return Ok(material);
    }
    if let Err(error) = &accepted {
        tracing::warn!(sandbox_id = %intent.sandbox_id, operation_id = %intent.operation_id, error = %error,
            "credential result persistence requires exact reconciliation");
    }

    let stored = read(&intent.sandbox_id, intent.generation).await?;
    let matched = stored.as_ref().map(|record| record.matches_mint(&material));
    match mint_readback_route(disposition, matched) {
        MintReadbackRoute::Retained => return stored.ok_or(CredentialError::Uncertain),
        MintReadbackRoute::Revoke => {
            if let Err(error) = retain_revocation(intent, &material).await {
                tracing::warn!(sandbox_id = %intent.sandbox_id, operation_id = %intent.operation_id, error = %error,
                    "rejected credential mint could not be durably handed off");
                return Err(CredentialError::Uncertain);
            }
            let id = &material.authority.provider_key_id;
            if let Err(error) = revoke_rejected_mint(id, revoke, inspect).await {
                tracing::warn!(sandbox_id = %intent.sandbox_id, operation_id = %intent.operation_id, error = %error,
                    "rejected credential mint could not be revoked");
            }
        }
        MintReadbackRoute::Uncertain => {}
    }
    Err(CredentialError::Uncertain)
}

// formal: core — Classify the provider reply, observe the same key when required and consume at most one retry. | credential_material_rules::rejected_mint_retry
async fn revoke_rejected_mint<RevokeResult, InspectResult>(
    id: &str,
    revoke: impl Fn(String) -> RevokeResult,
    inspect: impl Fn(String) -> InspectResult,
) -> Result<(), KeyIssuerError>
where
    RevokeResult: Future<Output = Result<(), KeyIssuerError>>,
    InspectResult: Future<Output = Result<bool, ProviderKeyListingError>>,
{
    let mut retry_available = true;
    loop {
        let error = match revoke(id.to_owned()).await {
            Ok(()) => return Ok(()),
            Err(error) => error,
        };
        let retry = match error {
            KeyIssuerError::Unavailable(_) => true,
            KeyIssuerError::Refused(status) => match rejected_mint_refusal(status) {
                RejectedMintRefusal::Retry => true,
                RejectedMintRefusal::Inspect => match inspect(id.to_owned()).await {
                    Ok(false) => return Ok(()),
                    Ok(true) => true,
                    Err(_) => false,
                },
                RejectedMintRefusal::Stop => false,
            },
            _ => false,
        };
        if !rejected_mint_retry(retry_available, retry) {
            return Err(error);
        }
        retry_available = false;
    }
}
