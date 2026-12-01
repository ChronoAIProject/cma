use super::*;

impl ManagedSandboxCredentials {
    pub(super) async fn observe_unknown(
        &self,
        sandbox: &Sandbox,
        intent: &CredentialIssuance,
        now: SystemTime,
        create: Option<(&MongoSandboxCredentialStore, &OperationContext)>,
    ) -> Result<CredentialMaterial, CredentialError> {
        if intent.next_check_at > rfc3339_at(now) {
            return Err(CredentialError::Uncertain);
        }
        if let Some((custody, ctx)) = create {
            if !custody
                .confirm_create_observation(sandbox, ctx, intent)
                .await
                .map_err(custody_error)?
            {
                return Err(CredentialError::Uncertain);
            }
        }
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
        let observation = match token {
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
        };
        match create {
            Some((custody, ctx)) => {
                custody
                    .record_create_observation(sandbox, ctx, intent, observation)
                    .await
            }
            None => {
                self.custody
                    .observe_issuance(sandbox, intent, observation, now)
                    .await
            }
        }
        .map_err(custody_error)?;
        tracing::debug!(sandbox_id = %sandbox.id, generation = intent.generation,
            "credential observation retained unresolved issuance for reconciliation");
        // Listing has no secret replay or operation finality contract. Neither
        // an empty list nor a matching key authorizes a second credential POST.
        Err(CredentialError::Uncertain)
    }
}
