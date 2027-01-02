//! Resolve authority from the same owner scope that admitted the managed Sandbox.
use super::*;
use layer2_core::sandbox::{
    store::WorkAuthority, RetirementAuthorityVersion, RetirementCredentialRecovery,
};

#[path = "application_retirement.rs"]
mod application_retirement;

impl ManagedSandboxCredentials {
    pub(crate) fn with_retirement_reauthorization(mut self: Arc<Self>, enabled: bool) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("credential controller is configured before use")
            .retirement_reauthorization_enabled = enabled;
        self
    }

    pub(super) async fn issuance_owner_authority(
        &self,
        sandbox: &Sandbox,
        token: &SecretValue,
    ) -> Option<RetirementAuthorityVersion> {
        if !self.retirement_reauthorization_enabled || !sandbox.credential.source.is_managed() {
            return None;
        }
        match self
            .tokens
            .retirement_authority_version(sandbox, token)
            .await
        {
            Ok(observed) => observed.map(|observed| observed.version),
            Err(_) => {
                tracing::debug!(sandbox_id = %sandbox.id, "Owner scope evidence unavailable during credential issuance");
                None
            }
        }
    }

    async fn custody_owner_authority(
        &self,
        sandbox: &Sandbox,
        key_id: &str,
    ) -> Result<Option<RetirementAuthorityVersion>, CredentialError> {
        let intent = self
            .custody
            .issuance(sandbox)
            .await
            .map_err(custody_error)?;
        if let Some(intent) = intent {
            if intent.sandbox_id != sandbox.id || intent.owner != sandbox.owner {
                return Err(CredentialError::Security(
                    "credential issuance crossed its sandbox boundary".into(),
                ));
            }
            if matches!(&intent.identity, IssuanceIdentity::Prepared { provider_identity, .. }
                if *provider_identity != self.issuer.provider_identity())
            {
                return Err(CredentialError::Security(
                    "credential issuance belongs to a different provider".into(),
                ));
            }
            if intent.state == IssuanceState::Accepted
                && matches!(intent.identity, IssuanceIdentity::Prepared { .. })
            {
                if let Some(material) = self.material(&sandbox.id, intent.generation).await? {
                    Self::check_retirement_material(sandbox, &material)?;
                    if material.authority.generation == intent.generation
                        && material.authority.provider_key_id == key_id
                    {
                        return Ok(intent.owner_authority);
                    }
                }
            }
        }
        Ok(None)
    }

    fn check_retirement_material(
        sandbox: &Sandbox,
        material: &CredentialMaterial,
    ) -> Result<(), CredentialError> {
        if material.sandbox_id != sandbox.id
            || material.owner != sandbox.owner
            || material.source != sandbox.credential.source
            || !material.matches_source()
        {
            return Err(CredentialError::Security(
                "credential custody crossed its sandbox boundary".into(),
            ));
        }
        Ok(())
    }

    // formal: blocked — Read materials after local misses, validate only the requested in-scope source, then read revocations after all misses. | async, MongoDB | Decided by retirement_custody::custody, retirement_custody::material_authority and retirement_custody::material_matches. Credential source equality supplies same_source. | sandbox::credential::tests::retirement_reauthorization_tests::retirement_claim_tests::custody_reads_stop_at_the_first_decisive_row
    async fn proves_retirement_key(
        &self,
        sandbox: &Sandbox,
        id: &str,
    ) -> Result<bool, CredentialError> {
        use cma_auth::retirement_custody::{custody, Custody, Inventory, Local, Material, Row};

        let keys = &sandbox.credential;
        let debt: Vec<_> = keys
            .revoke_debt
            .iter()
            .map(|key| key.provider_key_id.as_str())
            .collect();
        let local = Local {
            current: keys
                .current
                .as_ref()
                .map(|key| key.provider_key_id.as_str()),
            pending: keys
                .pending
                .as_ref()
                .map(|key| key.provider_key_id.as_str()),
            debt: &debt,
        };
        let mut decision = custody(id, local, None);
        if decision == Custody::ReadMaterials {
            let stored = self
                .custody
                .list(&sandbox.id)
                .await
                .map_err(custody_error)?;
            let mut materials: Vec<_> = stored
                .iter()
                .map(|m| Material {
                    row: Row {
                        owner: m.owner.as_str(),
                        sandbox: m.sandbox_id.as_str(),
                        id: &m.authority.provider_key_id,
                    },
                    same_source: m.source == keys.source,
                    matches_source: None,
                })
                .collect();
            let inventory = Inventory {
                owner: sandbox.owner.as_str(),
                sandbox: sandbox.id.as_str(),
                materials: &[],
                revocations: None,
            };
            loop {
                decision = custody(
                    id,
                    local,
                    Some(Inventory {
                        materials: &materials,
                        ..inventory
                    }),
                );
                let Custody::CheckSource(index) = decision else {
                    break;
                };
                materials[index].matches_source = Some(stored[index].matches_source());
            }
            if decision == Custody::ReadRevocations {
                let queued = self
                    .custody
                    .revocations(&sandbox.id)
                    .await
                    .map_err(custody_error)?;
                let rows: Vec<_> = queued
                    .iter()
                    .map(|debt| Row {
                        owner: debt.owner.as_str(),
                        sandbox: debt.sandbox_id.as_str(),
                        id: &debt.provider_key_id,
                    })
                    .collect();
                decision = custody(
                    id,
                    local,
                    Some(Inventory {
                        materials: &materials,
                        revocations: Some(&rows),
                        ..inventory
                    }),
                );
            }
        }
        match decision {
            Custody::Named | Custody::Displaced => Ok(true),
            Custody::Missing => Ok(false),
            Custody::BadMaterial => Err(CredentialError::Security(
                "credential custody crossed its sandbox boundary".into(),
            )),
            Custody::BadRevocation => Err(CredentialError::Security(
                "credential revocation crossed its sandbox boundary".into(),
            )),
            Custody::ReadMaterials | Custody::CheckSource(_) | Custody::ReadRevocations => {
                Err(CredentialError::RenewalAuthorityUnavailable)
            }
        }
    }

    async fn retirement_key_baseline(
        &self,
        sandbox: &Sandbox,
        id: &str,
    ) -> Result<Option<RetirementAuthorityVersion>, CredentialError> {
        let historical = self.custody_owner_authority(sandbox, id).await?;
        if historical.is_none() && !self.proves_retirement_key(sandbox, id).await? {
            return Ok(None);
        }
        match self.tokens.retirement_baseline(sandbox).await? {
            Some(mut baseline) => {
                if let Some(previous) =
                    historical.filter(|previous| previous.scope == baseline.scope)
                {
                    baseline.granted_at_ms = previous.granted_at_ms;
                }
                Ok(Some(baseline))
            }
            None => Ok(historical),
        }
    }

    async fn retirement_owner_token(
        &self,
        sandbox: &Sandbox,
    ) -> Result<Option<SecretValue>, CredentialError> {
        self.tokens
            .retirement_token(sandbox)
            .await
            .map_err(CredentialError::Unavailable)
    }

    pub(super) async fn revoke_managed_key(
        &self,
        sandbox: &Sandbox,
        id: &str,
    ) -> Result<(), CredentialError> {
        let current = || {
            use layer2_core::sandbox::store::ClaimedWork;
            WorkAuthority::current().is_ok_and(|claims| {
                claims.iter().any(|claim| {
                    matches!(claim.claimed(), ClaimedWork::Sandbox(row)
                    if row.owner == sandbox.owner && row.id == sandbox.id)
                })
            })
        };
        let recovery = sandbox.work.retirement_credential_recovery;
        if !self.uses_retirement_reauthorization(sandbox) {
            if recovery.is_some() {
                return Err(CredentialError::Security(
                    "retirement credential scope changed".into(),
                ));
            }
            let token = self
                .tokens
                .token_for_sandbox(sandbox)
                .await
                .map_err(CredentialError::Unavailable)?;
            let Some(token) = token else {
                if self
                    .end_retired_key(sandbox, id, token.is_none(), &current)
                    .await?
                {
                    return Ok(());
                }
                return Err(CredentialError::Security(
                    "the owner has no renewable NyxID authority".into(),
                ));
            };
            return self
                .issuer
                .revoke(id, token.expose())
                .await
                .map_err(classify_issuer);
        }
        let original = if recovery.is_none() {
            self.tokens.token_for_sandbox(sandbox).await
        } else {
            Ok(None)
        };
        let uses_original = matches!(original, Ok(Some(_)));
        let token = match original {
            Ok(Some(token)) => Some(token),
            Ok(None) => self.retirement_owner_token(sandbox).await?,
            // Another owner grant can still work, but a failed lookup cannot
            // authorize an application request.
            Err(error) => Some(
                self.retirement_owner_token(sandbox)
                    .await?
                    .ok_or(CredentialError::Unavailable(error))?,
            ),
        };
        let issued_under = if !uses_original {
            self.retirement_key_baseline(sandbox, id).await?
        } else {
            None
        };
        let Some(token) = token else {
            if self
                .end_retired_key(sandbox, id, token.is_none(), &current)
                .await?
            {
                return Ok(());
            }
            return Err(issued_under.map_or_else(
                || CredentialError::Security("the owner has no renewable NyxID authority".into()),
                |baseline| {
                    let previous = recovery
                        .and_then(|state| state.admitted)
                        .filter(|admitted| !uses_legacy_consent_scope(admitted, &baseline))
                        .unwrap_or(baseline);
                    CredentialError::OwnerReauthorization {
                        previous,
                        missing: true,
                    }
                },
            ));
        };
        let observed = self
            .tokens
            .retirement_authority_version(sandbox, &token)
            .await;
        let observed = if uses_original {
            observed.ok().flatten()
        } else {
            observed?
        };
        if let Some(recovery) = recovery {
            verify_retirement_admission(recovery, issued_under, observed)?;
        } else if !uses_original {
            let Some(previous) = issued_under else {
                return Err(CredentialError::Security(
                    "retirement key custody could not be verified".into(),
                ));
            };
            if observed.is_none_or(|proof| proof.version.scope != previous.scope) {
                return Err(CredentialError::OwnerReauthorization {
                    previous,
                    missing: true,
                });
            }
        }
        WorkAuthority::current()
            .map_err(|_| CredentialError::Unavailable("retirement work claim expired".into()))?;
        match self.issuer.revoke(id, token.expose()).await {
            Err(KeyIssuerError::Refused(401)) => {
                let baseline = match issued_under {
                    Some(version) => Some(version),
                    None => self.retirement_key_baseline(sandbox, id).await?,
                };
                if let Some(baseline) = baseline {
                    if let Some(previous) = observed
                        .map(|proof| proof.version)
                        .filter(|proof| proof.scope == baseline.scope)
                        .or_else(|| baseline.token_generation.map(|_| baseline))
                    {
                        return Err(CredentialError::OwnerReauthorization {
                            previous,
                            missing: false,
                        });
                    }
                }
                Err(classify_issuer(KeyIssuerError::Refused(401)))
            }
            result => result.map_err(classify_issuer),
        }
    }
}

fn uses_legacy_consent_scope(
    admitted: &RetirementAuthorityVersion,
    baseline: &RetirementAuthorityVersion,
) -> bool {
    admitted.token_generation.is_none() && baseline.token_generation.is_some()
}

fn verify_retirement_admission(
    recovery: RetirementCredentialRecovery,
    baseline: Option<RetirementAuthorityVersion>,
    observed: Option<RetirementAuthorityObservation>,
) -> Result<(), CredentialError> {
    let (Some(admitted), Some(baseline)) = (recovery.admitted, baseline) else {
        return Err(CredentialError::Security(
            "retirement credential scope could not be verified".into(),
        ));
    };
    let legacy = uses_legacy_consent_scope(&admitted, &baseline);
    if !legacy && baseline.scope != admitted.scope {
        return Err(CredentialError::Security(
            "retirement credential scope could not be verified".into(),
        ));
    }
    if let Some(proof) = observed.filter(|proof| {
        proof.version.scope == baseline.scope
            && proof.version.token_generation >= baseline.token_generation
    }) {
        // Older admissions stored the full provider consent digest.
        let current = if legacy {
            RetirementAuthorityVersion {
                scope: proof.consent_scope,
                token_generation: None,
                ..proof.version
            }
        } else {
            proof.version
        };
        if current == admitted {
            return Ok(());
        }
        if recovery.replacement_admission(proof.version).is_some() {
            return Err(CredentialError::RetirementAuthorityReplaced(proof.version));
        }
        if legacy {
            return Err(CredentialError::OwnerReauthorization {
                previous: proof.version,
                missing: false,
            });
        }
    }
    Err(CredentialError::OwnerReauthorization {
        previous: if legacy { baseline } else { admitted },
        missing: legacy,
    })
}

#[cfg(test)]
pub(super) fn retain_strongest_refusal(
    failure: &mut Option<CredentialError>,
    error: CredentialError,
) {
    fn priority(error: &CredentialError) -> u8 {
        match error {
            CredentialError::MissingConsent { .. }
            | CredentialError::Security(_)
            | CredentialError::ServiceNotGranted(_) => 3,
            CredentialError::Unavailable(_)
            | CredentialError::RenewalAuthorityUnavailable
            | CredentialError::WaitingForAccess
            | CredentialError::Uncertain => 2,
            CredentialError::RetirementAuthorityReplaced(_) => 1,
            CredentialError::OwnerReauthorization { .. }
            | CredentialError::RenewalApprovalRequired => 0,
        }
    }
    if let (
        Some(CredentialError::OwnerReauthorization {
            previous: current,
            missing: current_missing,
        }),
        CredentialError::OwnerReauthorization {
            previous: observed,
            missing,
        },
    ) = (failure.as_mut(), &error)
    {
        if current.scope != observed.scope {
            *failure = Some(CredentialError::Security(
                "credential revocation requires different owner scopes".into(),
            ));
        } else {
            if observed.granted_at_ms > current.granted_at_ms {
                *current = *observed;
            }
            *current_missing |= *missing;
        }
        return;
    }
    if failure
        .as_ref()
        .is_none_or(|existing| priority(&error) > priority(existing))
    {
        *failure = Some(error);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policy_or_custody_refusals_win_in_either_key_order() {
        let missing = CredentialError::OwnerReauthorization {
            previous: RetirementAuthorityVersion {
                grant: [1; 16],
                scope: [2; 32],
                granted_at_ms: 1,
                token_generation: None,
            },
            missing: true,
        };
        let policy = CredentialError::Security("fixture policy refusal".into());
        for (first, second) in [(missing.clone(), policy.clone()), (policy.clone(), missing)] {
            let mut outcome = None;
            retain_strongest_refusal(&mut outcome, first);
            retain_strongest_refusal(&mut outcome, second);
            assert_eq!(outcome, Some(policy.clone()));
        }
    }
}
