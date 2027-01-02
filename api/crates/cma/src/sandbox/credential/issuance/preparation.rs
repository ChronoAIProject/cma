//! Only read-only preparation can be repeated. The caller owns the one dispatch.
use super::*;
use cma_auth::access_gap::{
    key_access, key_step, BindingOffer, KeyAction, KeyObservation, KeyStep,
};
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

// formal: core — Only a confirmed exchange can change the original failure on a lifecycle key read. | access_gap::binding_offer
async fn confirmed_offer(
    grant: &IssuanceGrant<'_>,
    auth: Option<&crate::auth::AuthState>,
) -> Result<bool, CredentialError> {
    let (
        Some(auth),
        IssuanceGrant::Admitted {
            custody,
            fence: CredentialIssuanceFence::Create(ctx) | CredentialIssuanceFence::Revive(ctx),
        },
    ) = (auth, grant)
    else {
        return Ok(false);
    };
    if auth.key_access_off() {
        return Ok(false);
    }
    let unavailable = || CredentialError::Unavailable("owner access check unavailable".into());
    if custody
        .key_offer_confirmed(ctx)
        .await
        .map_err(|_| unavailable())?
    {
        return Ok(true);
    }
    match auth.probe_key_access().await {
        BindingOffer::Off => Ok(false),
        BindingOffer::Fault => Err(unavailable()),
        BindingOffer::Offered => {
            if !custody
                .remember_key_offer(ctx)
                .await
                .map_err(|_| unavailable())?
            {
                return Err(unavailable());
            }
            Ok(true)
        }
    }
}

impl ManagedSandboxCredentials {
    // formal: blocked — Read authority before preparation and renew once before reservation. | async, MongoDB and HTTP | Decided by access_gap::key_access and access_gap::key_step. | access_gap_preparation_renews_once_before_reservation_and_never_repeats_a_mint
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
        let missing =
            || CredentialError::Security("the owner has no renewable NyxID authority".into());
        let Some(mut token) = token else {
            let offered = Box::pin(confirmed_offer(grant, auth)).await?;
            return Err(if key_step(offered, None, false) == KeyStep::Wait {
                CredentialError::WaitingForAccess
            } else {
                missing()
            });
        };
        let services = sandbox.credential.effective_reaches();
        let admitted_fingerprint = match grant {
            IssuanceGrant::Admitted { .. } => Some(fingerprint::admitted(&services)?),
            #[cfg(test)]
            IssuanceGrant::Legacy { .. } => None,
        };
        let mut renewed = false;
        let mut offered = false;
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
                self.prepare_once(sandbox, operation_id, &token, &services)
                    .await
            }
            .await;
            let enabled = lifecycle && auth.is_some_and(|auth| auth.key_access_offered());
            let refusal =
                match attempt {
                    Ok(result) => break result,
                    // The service may have been allowed after this short token was issued.
                    Err(PreparationError::Credential(CredentialError::MissingConsent {
                        ..
                    })) if enabled && !renewed => None,
                    // A GitHub refusal alone says nothing about the owner's access.
                    // Even a confirming 401 must preserve the broker's original
                    // ServiceNotGranted when the exchange is off.
                    Err(PreparationError::Credential(
                        error @ CredentialError::ServiceNotGranted(_),
                    )) if enabled => {
                        let Some(connection) = sandbox.credential.selected_connection() else {
                            return Err(error);
                        };
                        let exact = ServiceId::new(&connection.connection_id);
                        if !matches!(
                            self.issuer
                                .confirm_service_scope(&sandbox.owner, token.expose(), &[exact])
                                .await,
                            Err(KeyIssuerError::Refused(401))
                        ) {
                            return Err(error);
                        }
                        Some((401, error))
                    }
                    Err(PreparationError::Credential(error)) => return Err(error),
                    Err(PreparationError::Issuer(error @ KeyIssuerError::Refused(status))) => {
                        if maintenance && matches!(status, 401 | 403) {
                            return Err(CredentialError::RenewalApprovalRequired);
                        }
                        Some((status, classify_issuer(error)))
                    }
                    Err(PreparationError::Issuer(error)) => return Err(classify_issuer(error)),
                };
            let original = if let Some((status, error)) = refusal {
                if status == 401 && !offered {
                    offered = Box::pin(confirmed_offer(grant, auth)).await?;
                }
                match key_step(offered, Some(status), renewed) {
                    KeyStep::Existing => return Err(error),
                    KeyStep::Wait => return Err(CredentialError::WaitingForAccess),
                    KeyStep::Renew => Some(error),
                }
            } else {
                None
            };
            renewed = true;
            let next = auth
                .ok_or_else(missing)?
                .renew_refused_credential(&sandbox.owner, &token)
                .await
                .map_err(|_| CredentialError::Unavailable("owner renewal unavailable".into()))?;
            let action = key_access(KeyObservation::Renewed {
                off: auth.is_some_and(|auth| auth.key_access_off()),
                original: original.is_some(),
                live: next.is_some(),
                confirmed: offered,
            });
            match (action, original, next) {
                (KeyAction::KeepFailure, Some(failure), _) => return Err(failure),
                (KeyAction::MissingAuthority, None, None) => return Err(missing()),
                (KeyAction::RetryPreparation, _, Some(live)) => token = live,
                (KeyAction::Wait, _, None) => return Err(CredentialError::WaitingForAccess),
                (KeyAction::ConfirmOffer, _, None) => {
                    let enabled = Box::pin(confirmed_offer(grant, auth)).await?;
                    return Err(if key_step(enabled, None, true) == KeyStep::Wait {
                        CredentialError::WaitingForAccess
                    } else {
                        missing()
                    });
                }
                _ => {
                    return Err(CredentialError::Unavailable(
                        "owner renewal unavailable".into(),
                    ))
                }
            }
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
