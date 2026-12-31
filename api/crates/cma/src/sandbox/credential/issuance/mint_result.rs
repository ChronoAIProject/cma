use super::*;
use cma_sandbox_ops::credential_material_rules::{
    mint_result_matches, mint_write_disposition, rejected_mint_refusal, MintWriteDisposition,
    RejectedMintRefusal,
};

impl ManagedSandboxCredentials {
    pub(super) async fn reconcile_mint_result(
        &self,
        grant: &IssuanceGrant<'_>,
        intent: &CredentialIssuance,
        material: CredentialMaterial,
        token: &SecretValue,
        accepted: Result<bool, CredentialCustodyError>,
    ) -> Result<CredentialMaterial, CredentialError> {
        let disposition = mint_write_disposition(&accepted);
        if matches!(disposition, MintWriteDisposition::Written) {
            return Ok(material);
        }
        if let Err(error) = &accepted {
            tracing::warn!(sandbox_id = %intent.sandbox_id, operation_id = %intent.operation_id, error = %error,
                "credential result persistence requires exact reconciliation");
        }

        let custody: &dyn SandboxCredentialCustody = match grant {
            IssuanceGrant::Admitted { custody, .. } => *custody,
            #[cfg(test)]
            IssuanceGrant::Legacy { .. } => self.custody.as_ref(),
        };
        let stored = custody
            .get(&intent.sandbox_id, intent.generation)
            .await
            .map_err(custody_error)?;
        match stored {
            Some(stored)
                if mint_result_matches(
                    stored.owner.as_str(),
                    material.owner.as_str(),
                    stored.source == material.source,
                    stored.authority == material.authority,
                    stored.github_route == material.github_route,
                    stored.value.expose() == material.value.expose(),
                ) =>
            {
                return Ok(stored);
            }
            None if matches!(disposition, MintWriteDisposition::Refused) => {
                // The guarded write refused this result and a fresh read found
                // no custody. Revoke only the exact key returned by this mint.
                let retained = match grant {
                    IssuanceGrant::Admitted { custody, .. } => {
                        custody
                            .prepare_rejected_mint_revocation(intent, &material)
                            .await
                    }
                    #[cfg(test)]
                    IssuanceGrant::Legacy { .. } => Ok(()),
                };
                if let Err(error) = retained {
                    tracing::warn!(sandbox_id = %intent.sandbox_id, operation_id = %intent.operation_id, error = %error,
                        "rejected credential mint could not be durably handed off");
                    return Err(CredentialError::Uncertain);
                }
                if let Err(error) = self
                    .revoke_rejected_mint(&material.authority.provider_key_id, token.expose())
                    .await
                {
                    tracing::warn!(sandbox_id = %intent.sandbox_id, operation_id = %intent.operation_id, error = %error,
                        "rejected credential mint could not be revoked");
                }
            }
            _ => {}
        }
        Err(CredentialError::Uncertain)
    }

    async fn revoke_rejected_mint(&self, id: &str, token: &str) -> Result<(), KeyIssuerError> {
        let mut retry_available = true;
        loop {
            let error = match self.issuer.revoke(id, token).await {
                Ok(()) => return Ok(()),
                Err(error) => error,
            };
            let retry = match error {
                KeyIssuerError::Unavailable(_) => true,
                KeyIssuerError::Refused(status) => match rejected_mint_refusal(status) {
                    RejectedMintRefusal::Retry => true,
                    RejectedMintRefusal::Inspect => {
                        match self.issuer.owner_has_active_key(id, token).await {
                            Ok(false) => return Ok(()),
                            Ok(true) => true,
                            Err(_) => false,
                        }
                    }
                    RejectedMintRefusal::Stop => false,
                },
                _ => false,
            };
            if !retry_available || !retry {
                return Err(error);
            }
            retry_available = false;
        }
    }
}
