//! Only read-only preparation can be repeated. The caller owns the one dispatch.
use super::*;
use cma_auth::access_gap::{key_step, KeyStep};
use cma_auth::auth::keys::PreparedMint;

#[derive(thiserror::Error, Debug)]
enum PreparationError {
    #[error("credential preparation failed")]
    Credential(#[from] CredentialError),
    #[error("issuer preparation failed")]
    Issuer(#[from] KeyIssuerError),
}

type Prepared = (
    SecretValue,
    Option<String>,
    PreparedMint,
    Option<layer3_adapter::GithubCredentialRoute>,
    Option<layer2_core::sandbox::RetirementAuthorityVersion>,
);

impl ManagedSandboxCredentials {
    // formal: core — Only a refused read can renew the selected owner's credential before reservation. | access_gap::key_step
    pub(super) async fn prepare_credential(
        &self,
        sandbox: &Sandbox,
        grant: &IssuanceGrant<'_>,
        operation_id: &str,
    ) -> Result<Prepared, CredentialError> {
        let maintenance = matches!(
            grant,
            IssuanceGrant::Admitted {
                fence: CredentialIssuanceFence::Active(_),
                ..
            }
        );
        let revive = matches!(
            grant,
            IssuanceGrant::Admitted {
                fence: CredentialIssuanceFence::Revive(_),
                ..
            }
        );
        let lifecycle = revive
            || matches!(
                grant,
                IssuanceGrant::Admitted {
                    fence: CredentialIssuanceFence::Create(_),
                    ..
                }
            );
        let (token, auth, expired_api_approval) = if maintenance {
            let owner = self
                .tokens
                .maintenance_owner_token(sandbox, &SystemTime::now)
                .await?;
            (Some(owner.value), None, owner.expired_api_approval)
        } else {
            let (value, auth) = self
                .tokens
                .preparation_authority(sandbox)
                .await
                .map_err(CredentialError::Unavailable)?;
            (value, auth, None)
        };
        let mut token = token.ok_or_else(|| {
            if lifecycle && key_step(false, None, false) == KeyStep::Wait {
                CredentialError::WaitingForAccess
            } else {
                CredentialError::Security("the owner has no renewable NyxID authority".into())
            }
        })?;
        let services = sandbox.credential.effective_reaches();
        let admitted_fingerprint = match grant {
            IssuanceGrant::Admitted { .. } => Some(fingerprint::admitted(&services)?),
            #[cfg(test)]
            IssuanceGrant::Legacy { .. } => None,
        };
        let mut renewed = false;
        let (prepared, github_route) = loop {
            let attempt = async {
                if let Some(auth) = auth.filter(|_| revive) {
                    let required = owner_tokens::effective_credential_services(sandbox)
                        .into_iter()
                        .collect::<Vec<_>>();
                    if let Some((services, consent_url)) = auth
                        .missing_key_services(&sandbox.owner, &self.issuer, &token, &required)
                        .await?
                    {
                        return Err(PreparationError::Credential(
                            CredentialError::MissingConsent {
                                services,
                                consent_url,
                            },
                        ));
                    }
                }
                let result = self
                    .prepare_once(sandbox, operation_id, &token, &services)
                    .await;
                // The repository broker can also be refused by GitHub. Only a
                // separate issuer refusal identifies the owner's access as ended.
                if matches!(
                    &result,
                    Err(PreparationError::Credential(
                        CredentialError::ServiceNotGranted(_)
                    ))
                ) && lifecycle
                    && auth.is_some_and(|auth| auth.key_access_offered())
                {
                    if let Some(connection) = sandbox.credential.selected_connection() {
                        let exact = ServiceId::new(&connection.connection_id);
                        if let Err(error @ KeyIssuerError::Refused(401)) = self
                            .issuer
                            .confirm_service_scope(&sandbox.owner, token.expose(), &[exact])
                            .await
                        {
                            return Err(error.into());
                        }
                    }
                }
                result
            }
            .await;
            let enabled = lifecycle && auth.is_some_and(|auth| auth.key_access_offered());
            match attempt {
                Ok(result) => break result,
                // The service may have been allowed after this short token was issued.
                Err(PreparationError::Credential(CredentialError::MissingConsent { .. }))
                    if enabled && !renewed => {}
                Err(PreparationError::Credential(error)) => return Err(error),
                Err(PreparationError::Issuer(error @ KeyIssuerError::Refused(status))) => {
                    if maintenance && matches!(status, 401 | 403) {
                        return Err(CredentialError::RenewalApprovalRequired);
                    }
                    match key_step(enabled, Some(status), renewed) {
                        KeyStep::Existing => return Err(classify_issuer(error)),
                        KeyStep::Wait => return Err(CredentialError::WaitingForAccess),
                        KeyStep::Renew => {}
                    }
                }
                Err(PreparationError::Issuer(error)) => return Err(classify_issuer(error)),
            }
            renewed = true;
            token = auth
                .ok_or(CredentialError::WaitingForAccess)?
                .renew_refused_credential(&sandbox.owner, &token)
                .await
                .map_err(|_| CredentialError::Unavailable("owner renewal unavailable".into()))?
                .ok_or(CredentialError::WaitingForAccess)?;
        };
        let owner_authority = self.issuance_owner_authority(sandbox, &token).await;
        if let Some(approval) = expired_api_approval {
            let required = prepared
                .allowed_service_ids()
                .iter()
                .cloned()
                .map(ServiceId::new)
                .collect();
            self.tokens
                .require_renewal_scope(sandbox, &token, approval, &required)
                .await?;
        }
        Ok((
            token,
            admitted_fingerprint,
            prepared,
            github_route,
            owner_authority,
        ))
    }

    // formal: no decision — Resolve the exact selected connection and perform the issuer's ordinary scope plan.
    async fn prepare_once(
        &self,
        sandbox: &Sandbox,
        operation_id: &str,
        token: &SecretValue,
        services: &[ServiceId],
    ) -> Result<(PreparedMint, Option<layer3_adapter::GithubCredentialRoute>), PreparationError>
    {
        let selection = sandbox.credential.selected_connection();
        let initial = sandbox.credential.selected_repository_connection();
        let requirement = initial.map(|connection| connection.requirement);
        let (prepared, github_route) = if let Some(selection) = selection {
            if selection.service.as_str() != crate::trigger::GITHUB_SERVICE {
                return Err(CredentialError::Security(
                    "unsupported service connection selection".into(),
                )
                .into());
            }
            let broker = self.exact_connections.as_ref().ok_or_else(|| {
                CredentialError::Unavailable("selected connection issuance is unavailable".into())
            })?;
            use crate::trigger::GitHubRepositoryNeed;
            use layer2_core::sandbox::RepositoryCredentialRequirement;
            let proof = match requirement {
                Some(requirement) => {
                    let need = match requirement {
                        RepositoryCredentialRequirement::PublicRepositoryWrite => {
                            GitHubRepositoryNeed::PublicRepositoryWrite
                        }
                        RepositoryCredentialRequirement::PrivateRepositoryRead => {
                            GitHubRepositoryNeed::PrivateRepositoryRead
                        }
                    };
                    broker
                        .verify_github_token_for(token, &selection.connection_id, need)
                        .await
                }
                None => {
                    broker
                        .verify_github_repo_token(token, &selection.connection_id)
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
                    operation_id,
                    &sandbox.owner,
                    token.expose(),
                    services,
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
                .await?;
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
                    )
                    .into());
                }
            }
            (prepared, Some(route))
        } else {
            let prepared = self
                .issuer
                .prepare_mint(operation_id, &sandbox.owner, token.expose(), services)
                .await?;
            (prepared, None)
        };
        Ok((prepared, github_route))
    }
}
