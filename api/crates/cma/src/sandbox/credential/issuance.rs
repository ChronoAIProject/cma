//! Durable no-resend custody for a managed credential obligation.
use super::*;
use crate::sandbox::worker::credential_rotation::{
    retained_pending_requires_replacement, CredentialIssuanceFence, CredentialMaintenanceGrant,
};
use crate::sandbox::worker::execution::persisted_sandbox_status;
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::store::{MongoSandboxCredentialStore, MongoSandboxStore};
use cma_sandbox_ops::credential_create;
use cma_sandbox_ops::credential_fingerprint;
use cma_sandbox_ops::credential_mint_result;
pub(crate) use cma_sandbox_ops::credential_material::{
    CredentialIssuance, IssuanceIdentity, IssuanceState,
};
use cma_sandbox_ops::credential_material_rules::{
    issuance_generation_allowed, issuance_operation_allowed, CredentialIssuanceOperation,
    IssuanceResume,
};
#[cfg(test)]
use layer2_core::operation_keys::DeterministicKeyTree;
use layer2_core::sandbox::RepositoryCredentialRequirement;
use layer2_core::ServiceId;

#[cfg(test)]
#[derive(Debug, Clone, Copy)]
pub(crate) enum IssuanceObservation {
    MetadataOnly { matches: usize },
    Unavailable,
}

enum IssuanceGrant<'a> {
    #[cfg(test)]
    Legacy { holder: &'a str, fence: u64 },
    Admitted {
        custody: &'a MongoSandboxCredentialStore,
        fence: CredentialIssuanceFence<'a>,
    },
}

impl ManagedSandboxCredentials {
    #[cfg(test)]
    pub(super) async fn issue_protected(
        &self,
        sandbox: &Sandbox,
        generation: u64,
        now: SystemTime,
    ) -> Result<CredentialMaterial, CredentialError> {
        let original =
            sandbox.work.lease.as_ref().ok_or_else(|| {
                CredentialError::Security("credential work claim is absent".into())
            })?;
        let authorized = layer2_core::sandbox::store::WorkAuthority::current()
            .map_err(|_| CredentialError::Uncertain)?.iter().any(|authority| {
                matches!(authority.claimed(), layer2_core::sandbox::store::ClaimedWork::Sandbox(row)
                    if row.id == sandbox.id && row.owner == sandbox.owner
                    && row.work.lease.as_ref().is_some_and(|lease| lease.holder == original.holder && lease.fence == original.fence))
            });
        if !authorized {
            return Err(CredentialError::Uncertain);
        }
        self.issue_with_grant(
            sandbox,
            generation,
            now,
            IssuanceGrant::Legacy {
                holder: &original.holder,
                fence: original.fence,
            },
        )
        .await
    }

    // formal: core — Bind the original create custody and mint effects to the shared credential route | credential_create::rules::credential_create_route
    pub(crate) async fn issue_for_create(
        &self,
        custody: &MongoSandboxCredentialStore,
        sandbox: &Sandbox,
        operation: &OperationContext,
        now: SystemTime,
    ) -> Result<CredentialMaterial, CredentialError> {
        credential_create::issue_for_create(
            sandbox,
            operation,
            |generation| async move {
                custody.get(&sandbox.id, generation).await.map_err(custody_error)
            },
            |generation| self.issue_with_grant(
                sandbox,
                generation,
                now,
                IssuanceGrant::Admitted {
                    custody,
                    fence: CredentialIssuanceFence::Create(operation),
                },
            ),
        )
        .await
    }

    pub(crate) async fn issue_for_revive(
        &self,
        store: &MongoSandboxStore,
        custody: &MongoSandboxCredentialStore,
        sandbox: &Sandbox,
        operation: &OperationContext,
        generation: u64,
        now: SystemTime,
    ) -> Result<CredentialMaterial, CredentialError> {
        if !issuance_operation_allowed(
            operation.sandbox_id.as_str(),
            sandbox.id.as_str(),
            CredentialIssuanceOperation::Revive,
            operation.lease.op_kind,
            operation.lease.phase,
        ) || sandbox.validate().is_err()
            || !sandbox.credential.source.is_managed()
            || !issuance_generation_allowed(
                sandbox
                    .credential
                    .pending
                    .as_ref()
                    .map(|pending| pending.generation),
                sandbox.credential.key_generation,
                generation,
            )
        {
            return Err(CredentialError::Security(
                "credential issuance does not match the admitted revival".into(),
            ));
        }
        let status = persisted_sandbox_status(operation.lease.op_kind)
            .map_err(|_| CredentialError::Uncertain)?;
        let claim = store
            .sandbox_phases(status.as_str())
            .confirm_claim(operation)
            .await
            .map_err(|_| CredentialError::Uncertain)?;
        if claim != Confirmed::Applied(()) {
            return Err(CredentialError::Uncertain);
        }
        self.issue_with_grant(
            sandbox,
            generation,
            now,
            IssuanceGrant::Admitted {
                custody,
                fence: CredentialIssuanceFence::Revive(operation),
            },
        )
        .await
    }

    pub(crate) async fn issue_for_maintenance(
        &self,
        custody: &MongoSandboxCredentialStore,
        sandbox: &Sandbox,
        authority: &CredentialMaintenanceGrant,
        now: SystemTime,
    ) -> Result<CredentialMaterial, CredentialError> {
        let generation = sandbox
            .credential
            .next_generation()
            .ok_or(CredentialError::Uncertain)?;
        if sandbox.validate().is_err()
            || sandbox.status != layer2_core::sandbox::SandboxStatus::Active
            || !sandbox.credential.source.is_managed()
            || (sandbox.credential.pending.is_some()
                && !retained_pending_requires_replacement(sandbox)
                    .map_err(|_| CredentialError::Uncertain)?)
        {
            return Err(CredentialError::Uncertain);
        }
        self.issue_with_grant(
            sandbox,
            generation,
            now,
            IssuanceGrant::Admitted {
                custody,
                fence: CredentialIssuanceFence::Active(authority),
            },
        )
        .await
    }

    async fn issue_with_grant(
        &self,
        sandbox: &Sandbox,
        generation: u64,
        now: SystemTime,
        grant: IssuanceGrant<'_>,
    ) -> Result<CredentialMaterial, CredentialError> {
        let (keys, holder, fence, custody) = match &grant {
            #[cfg(test)]
            IssuanceGrant::Legacy { holder, fence } => (
                sandbox
                    .operation_lease()
                    .filter(|lease| lease.owner_member == *holder && lease.op_fence == *fence)
                    .map_or_else(
                        || {
                            DeterministicKeyTree::new(
                                sandbox.id.as_str(),
                                "retained-credential-issuance",
                                generation,
                            )
                        },
                        |lease| lease.effect_keys(sandbox.id.as_str()),
                    ),
                *holder,
                *fence,
                self.custody.as_ref(),
            ),
            IssuanceGrant::Admitted { custody, fence } => {
                let (keys, member, origin) = match fence {
                    CredentialIssuanceFence::Create(operation)
                    | CredentialIssuanceFence::Revive(operation) => (
                        operation.keys(),
                        operation.lease.owner_member.as_str(),
                        operation.lease.originating_fence(),
                    ),
                    CredentialIssuanceFence::Active(grant) => (
                        grant
                            .effect_keys(sandbox, generation)
                            .map_err(|_| CredentialError::Uncertain)?,
                        grant.member.as_str(),
                        u64::try_from(grant.write_fence).map_err(|_| CredentialError::Uncertain)?,
                    ),
                };
                (
                    keys,
                    member,
                    origin,
                    *custody as &dyn SandboxCredentialCustody,
                )
            }
        };
        let operation_id = keys.credential_issuance_key().to_string();
        let previous = custody.issuance(sandbox).await.map_err(custody_error)?;
        if let Some(intent) = &previous {
            let resume = cma_sandbox_ops::credential_material::resume_credential_issuance(
                intent,
                sandbox,
                &operation_id,
                generation,
                matches!(grant, IssuanceGrant::Admitted { .. }),
            );
            match resume {
                IssuanceResume::Foreign => {
                    return Err(CredentialError::Security(
                        "credential obligation changed owner".into(),
                    ));
                }
                IssuanceResume::Observe => match &grant {
                    #[cfg(test)]
                    IssuanceGrant::Legacy { .. } => {
                        return self.observe_unknown(sandbox, intent, now).await;
                    }
                    IssuanceGrant::Admitted { .. } => return Err(CredentialError::Uncertain),
                },
                IssuanceResume::Uncertain => return Err(CredentialError::Uncertain),
                IssuanceResume::Replay => {
                    let material = custody
                        .get(&sandbox.id, generation)
                        .await
                        .map_err(custody_error)?
                        .ok_or(CredentialError::Uncertain)?;
                    let admitted_lease = match &grant {
                        IssuanceGrant::Admitted {
                            fence: CredentialIssuanceFence::Create(operation)
                                | CredentialIssuanceFence::Revive(operation),
                            ..
                        } => Some(&operation.lease),
                        _ => None,
                    };
                    return credential_fingerprint::replay_material(
                        material,
                        sandbox,
                        admitted_lease,
                        intent,
                        now,
                    );
                }
                IssuanceResume::New => {}
            }
        }
        if sandbox.credential.next_generation() != Some(generation) {
            return Err(CredentialError::Security(
                "credential obligation is not current".into(),
            ));
        }
        if let Some(existing) = custody
            .get(&sandbox.id, generation)
            .await
            .map_err(custody_error)?
        {
            if matches!(grant, IssuanceGrant::Admitted { .. }) {
                return Err(CredentialError::Uncertain);
            }
            return existing.into_owned_by(sandbox);
        }
        if !sandbox.credential.source.is_managed() {
            return Err(CredentialError::Security(
                "provided credential is absent from custody".into(),
            ));
        }
        let token = self.owner_token(sandbox).await?;
        // All safe preparation failures occur before any durable intent. A
        // successor may repeat preparation, but cannot repeat a possible POST.
        let services = sandbox.credential.effective_reaches();
        let admitted_fingerprint = match grant {
            IssuanceGrant::Admitted { .. } => Some(credential_fingerprint::admitted(&services)?),
            #[cfg(test)]
            IssuanceGrant::Legacy { .. } => None,
        };
        let selection = sandbox.credential.selected_connection();
        let initial = sandbox.credential.selected_repository_connection();
        let requirement = initial.map(|connection| connection.requirement);
        let (prepared, github_route) = if let Some(selection) = selection {
            if selection.service.as_str() != crate::trigger::GITHUB_SERVICE {
                return Err(CredentialError::Security(
                    "unsupported service connection selection".into(),
                ));
            }
            let broker = self.exact_connections.as_ref().ok_or_else(|| {
                CredentialError::Unavailable("selected connection issuance is unavailable".into())
            })?;
            let proof = match requirement {
                Some(requirement) => {
                    broker
                        .verify_github_token_for(&token, &selection.connection_id, requirement)
                        .await
                }
                None => {
                    broker
                        .verify_github_repo_token(&token, &selection.connection_id)
                        .await
                }
            }
            .map_err(|error| match error {
                layer2_core::trigger_domain::ServiceConnectionError::Refused
                | layer2_core::trigger_domain::ServiceConnectionError::NotFound => {
                    CredentialError::ServiceNotGranted(selection.service.clone())
                }
                _ => CredentialError::Unavailable(
                    "selected GitHub connection could not be verified".into(),
                ),
            })?;
            let (prepared, mut route) = self
                .issuer
                .prepare_mint_with_connection(
                    &operation_id,
                    &sandbox.owner,
                    token.expose(),
                    &services,
                    (&ServiceId::new(crate::trigger::GITHUB_SERVICE), proof.id()),
                    |other_services| {
                        let route = layer3_adapter::GithubCredentialRoute {
                            service_id: proof.id().into(),
                            catalog_id: proof.catalog_id().into(),
                            repository_scope: None,
                            other_services: other_services
                                .into_iter()
                                .map(|service| layer3_adapter::PlatformServiceRoute {
                                    service_id: service.id,
                                    slug: service.slug,
                                    catalog_id: service.catalog_id,
                                })
                                .collect(),
                        };
                        route
                            .is_valid()
                            .then_some(route)
                            .ok_or(KeyIssuerError::UnexpectedAuthority)
                    },
                )
                .await
                .map_err(classify_issuer)?;
            if let (Some(requirement), Some(initial)) =
                (requirement, sandbox.credential.source.initial_connection())
            {
                route.repository_scope = Some(layer3_adapter::GithubRepositoryScope {
                    repository: initial.repository.clone(),
                    required_scope: match requirement {
                        RepositoryCredentialRequirement::PublicRepositoryWrite => {
                            layer3_adapter::GithubRepositoryScopeNeed::PublicRepo
                        }
                        RepositoryCredentialRequirement::PrivateRepositoryRead => {
                            layer3_adapter::GithubRepositoryScopeNeed::Repo
                        }
                    },
                    manage_url: proof.manage_url,
                });
                if !route.is_valid() {
                    return Err(CredentialError::Security(
                        "GitHub repository scope authority is invalid".into(),
                    ));
                }
            }
            (prepared, Some(route))
        } else {
            let prepared = self
                .issuer
                .prepare_mint(&operation_id, &sandbox.owner, token.expose(), &services)
                .await
                .map_err(classify_issuer)?;
            (prepared, None)
        };
        let owner_authority = self.issuance_owner_authority(sandbox, &token).await;
        let intent = CredentialIssuance {
            operation_id,
            sandbox_id: sandbox.id.clone(),
            owner: sandbox.owner.clone(),
            generation,
            identity: IssuanceIdentity::Prepared {
                provider_identity: prepared.provider_identity().into(),
                request_digest: prepared.request_digest().into(),
            },
            owner_authority,
            original_holder: holder.to_owned(),
            original_fence: fence,
            created_at: rfc3339_at(now),
            next_check_at: rfc3339_at(now + std::time::Duration::from_secs(30)),
            state: IssuanceState::Unknown,
        };
        let reserved = match &grant {
            #[cfg(test)]
            IssuanceGrant::Legacy { .. } => self.custody.begin_issuance(sandbox, &intent).await,
            IssuanceGrant::Admitted { custody, fence } => {
                custody
                    .reserve_issued_credential(sandbox, *fence, &intent)
                    .await
            }
        };
        if !reserved.map_err(custody_error)? {
            return Err(CredentialError::Uncertain);
        }
        // An uncertain intent acknowledgement intentionally never reaches this
        // consuming call. Losing availability here preserves no-resend custody.
        let minted = prepared.dispatch().await.map_err(|failure| {
            tracing::warn!(sandbox_id = %sandbox.id, operation_id = %intent.operation_id, generation,
                phase = failure.phase, http_status = failure.http_status,
                "credential dispatch outcome is uncertain; automatic mint retry refused");
            CredentialError::Uncertain
        })?;
        let material = CredentialMaterial {
            source: sandbox.credential.source.clone(),
            github_route,
            sandbox_id: sandbox.id.clone(),
            owner: sandbox.owner.clone(),
            authority: SandboxCredentialAuthority {
                generation,
                provider_key_id: minted.id,
                provider_state_version: minted.state_version,
                issued_at: intent.created_at.clone(),
                expires_at: rfc3339_at(minted.expires_at),
                // Dispatch has verified the exact provider grant.
                grant_fingerprint: admitted_fingerprint.unwrap_or(minted.grant_fingerprint),
            },
            value: minted.value,
        };
        let accepted = match &grant {
            #[cfg(test)]
            IssuanceGrant::Legacy { .. } => self
                .custody
                .accept_issuance(sandbox, &intent, &material)
                .await
                .map(|()| true),
            IssuanceGrant::Admitted { custody, fence } => {
                custody
                    .accept_issued_credential(sandbox, *fence, &intent, &material)
                    .await
            }
        };
        let issuer = self.issuer.as_ref();
        let owner_token = token.expose();
        credential_mint_result::reconcile_mint_result(
            &intent,
            material,
            accepted,
            async |sandbox_id, generation| {
                let custody: &dyn SandboxCredentialCustody = match &grant {
                    IssuanceGrant::Admitted { custody, .. } => *custody,
                    #[cfg(test)]
                    IssuanceGrant::Legacy { .. } => self.custody.as_ref(),
                };
                custody.get(sandbox_id, generation).await.map_err(custody_error)
            },
            async |intent, material| match &grant {
                IssuanceGrant::Admitted { custody, .. } => {
                    custody.prepare_rejected_mint_revocation(intent, material).await
                }
                #[cfg(test)]
                IssuanceGrant::Legacy { .. } => Ok(()),
            },
            |id| async move { issuer.revoke(&id, owner_token).await },
            |id| async move { issuer.owner_has_active_key(&id, owner_token).await },
        )
        .await
    }
}

#[cfg(test)]
mod observation;
