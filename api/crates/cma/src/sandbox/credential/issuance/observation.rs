use super::*;

impl ManagedSandboxCredentials {
    #[cfg(test)]
    pub(super) async fn observe_unknown(
        &self,
        sandbox: &Sandbox,
        intent: &CredentialIssuance,
        now: SystemTime,
    ) -> Result<CredentialMaterial, CredentialError> {
        if intent.next_check_at <= rfc3339_at(now) {
            let observation = self.observe_issuer(sandbox, intent).await;
            self.custody
                .observe_issuance(sandbox, intent, observation, now)
                .await
                .map_err(custody_error)?;
            tracing::debug!(sandbox_id = %sandbox.id, generation = intent.generation,
                "credential observation retained unresolved issuance for reconciliation");
        }
        Err(CredentialError::Uncertain)
    }

    pub(super) async fn observe_numbered_create(
        &self,
        sandbox: &Sandbox,
        intent: &CredentialIssuance,
        now: SystemTime,
        custody: &MongoSandboxCredentialStore,
        ctx: &OperationContext,
    ) -> Result<CredentialMaterial, CredentialError> {
        if intent.next_check_at > rfc3339_at(now)
            || !custody
                .confirm_create_observation(sandbox, ctx, intent)
                .await
                .map_err(custody_error)?
        {
            return Err(CredentialError::Uncertain);
        }

        let observation = self.observe_issuer(sandbox, intent).await;
        custody
            .record_create_observation(sandbox, ctx, intent, observation)
            .await
            .map_err(custody_error)?;
        tracing::debug!(sandbox_id = %sandbox.id, generation = intent.generation,
            "credential observation retained unresolved issuance for reconciliation");
        // Inventory supplies metadata. Keep the original obligation unresolved.
        Err(CredentialError::Uncertain)
    }

    async fn observe_issuer(
        &self,
        sandbox: &Sandbox,
        intent: &CredentialIssuance,
    ) -> IssuanceObservation {
        let identity_matches = match &intent.identity {
            IssuanceIdentity::Prepared {
                provider_identity, ..
            } => provider_identity == &self.issuer.provider_identity(),
            IssuanceIdentity::LegacyUnobserved => true,
        };
        let provider_key_name = match intent.identity {
            IssuanceIdentity::Prepared { .. } => intent.operation_id.as_str(),
            IssuanceIdentity::LegacyUnobserved => intent.sandbox_id.as_str(),
        };
        let token = if identity_matches {
            self.owner_token(sandbox).await.ok()
        } else {
            None
        };
        match token {
            Some(token) => match self.issuer.owned_keys(token.expose()).await {
                Ok(keys) => IssuanceObservation::MetadataOnly {
                    matches: keys
                        .iter()
                        .filter(|key| key.credential_id == provider_key_name)
                        .count(),
                },
                Err(_) => IssuanceObservation::Unavailable,
            },
            // Missing current credentials or a changed endpoint is not proof
            // that the original effect failed. Keep bounded reconciliation due.
            None => IssuanceObservation::Unavailable,
        }
    }
}
