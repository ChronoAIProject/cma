//! Only read-only preparation can be repeated. The caller owns the one dispatch.
use super::*;
use cma_auth::access_gap::{
    key_access, key_step, KeyAction as Step, KeyFailure, KeyObservation as Seen, KeyStep, KeyUse,
    RepositoryNeed,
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

// formal: no decision — Project the kind of the supplied issuance grant.
fn key_use(grant: &IssuanceGrant<'_>) -> KeyUse {
    match grant {
        #[cfg(test)]
        IssuanceGrant::Legacy { .. } => KeyUse::Legacy,
        IssuanceGrant::Admitted { fence, .. } => match fence {
            CredentialIssuanceFence::Create(_) => KeyUse::Create,
            CredentialIssuanceFence::Revive(_) => KeyUse::Revive,
            CredentialIssuanceFence::Active(_) => KeyUse::Maintenance,
        },
    }
}

// formal: no decision — Return the temporary access check error.
fn unavailable() -> CredentialError {
    CredentialError::Unavailable("owner access check unavailable".into())
}

// formal: blocked — Read the switch before the receipt, then probe only on a miss and persist a positive answer before waiting. | async, MongoDB and HTTP | Decided by access_gap::key_access and access_offer::offer_step. | sandbox::worker_tests::native_suspension_tests::runtime_update_tests::worker_fixture::revive_branch_worker_stack::revive_access_tests::a_positive_probe_cannot_park_create_when_the_offer_write_fails
async fn confirmed_offer(
    grant: &IssuanceGrant<'_>,
    auth: Option<&crate::auth::AuthState>,
) -> Result<bool, CredentialError> {
    let action = key_access(Seen::Offer {
        usage: key_use(grant),
        auth: auth.is_some(),
    });
    let (auth, custody, ctx) = match (action, auth, grant) {
        (Step::Off, _, _) => return Ok(false),
        (
            Step::CheckSwitch,
            Some(auth),
            IssuanceGrant::Admitted {
                custody,
                fence: CredentialIssuanceFence::Create(ctx) | CredentialIssuanceFence::Revive(ctx),
            },
        ) => (auth, custody, ctx),
        _ => return Err(unavailable()),
    };
    match key_access(Seen::Switch {
        off: auth.key_access_off(),
    }) {
        Step::Off => return Ok(false),
        Step::ReadReceipt => {}
        _ => return Err(unavailable()),
    }
    match key_access(Seen::Receipt(custody.key_offer_confirmed(ctx).await.ok())) {
        Step::Offered => return Ok(true),
        Step::Probe => {}
        _ => return Err(unavailable()),
    }
    match key_access(Seen::Probe(auth.probe_key_access().await)) {
        Step::Off => Ok(false),
        Step::Remember => {
            match key_access(Seen::Remembered(custody.remember_key_offer(ctx).await.ok())) {
                Step::Offered => Ok(true),
                _ => Err(unavailable()),
            }
        }
        _ => Err(unavailable()),
    }
}

impl ManagedSandboxCredentials {
    // formal: blocked — Read owner authority and consent before issuer preparation, renew once on refusal and check expired approval before reservation. | async, MongoDB and HTTP | Decided by consent_targets::key_scope and access_gap::key_access and access_gap::key_step and maintenance_rules::issuer_http_refusal and access_offer::offer_step and access_renewal::renewal_step and access_consent::review_services and access_consent::missing_names and auth::owner_renewal_rules::approval_bearer_route. | sandbox::worker_tests::native_pool_tests::admission_conflict::access_gap_preparation_renews_once_before_reservation_and_never_repeats_a_mint
    pub(super) async fn prepare_credential(
        &self,
        sandbox: &Sandbox,
        grant: &IssuanceGrant<'_>,
        operation_id: &str,
    ) -> Result<Prepared, CredentialError> {
        let usage = key_use(grant);
        let source = key_access(Seen::Owner(usage));
        let (token, auth, expired_api_approval) = match source {
            Step::MaintenanceOwner => {
                let owner = self
                    .tokens
                    .maintenance_owner_token(sandbox, &SystemTime::now)
                    .await?;
                (Some(owner.value), None, owner.expired_api_approval)
            }
            Step::PreparationOwner => {
                let (value, auth) = self
                    .tokens
                    .preparation_authority(sandbox)
                    .await
                    .map_err(CredentialError::Unavailable)?;
                (value, auth, None)
            }
            _ => return Err(unavailable()),
        };
        let missing =
            || CredentialError::Security("the owner has no renewable NyxID authority".into());
        let absent = |enabled, renewed| match key_step(enabled, None, renewed) {
            KeyStep::Wait => CredentialError::WaitingForAccess,
            KeyStep::Existing => missing(),
            _ => unavailable(),
        };
        let action = key_access(Seen::Token {
            usage,
            present: token.is_some(),
        });
        let mut token = match (action, token) {
            (Step::ConfirmOffer, None) => {
                return Err(absent(Box::pin(confirmed_offer(grant, auth)).await?, false))
            }
            (Step::Fingerprint | Step::Prepare, Some(token)) => token,
            _ => return Err(unavailable()),
        };
        let scope = owner_tokens::credential_key_scope(sandbox);
        let admitted_fingerprint = match action {
            Step::Fingerprint => Some(fingerprint::admitted(&scope.services)?),
            Step::Prepare => None,
            _ => return Err(unavailable()),
        };
        let mut renewed = false;
        let mut confirmed = false;
        let (prepared, github_route) = loop {
            let attempt = async {
                let review = key_access(Seen::Review {
                    usage,
                    auth: auth.is_some(),
                });
                match (review, auth) {
                    (Step::ReviewConsent, Some(auth)) => {
                        let required = scope.consent.iter().cloned().collect::<Vec<_>>();
                        let missing = auth
                            .missing_key_services(&sandbox.owner, &self.issuer, &token, &required)
                            .await?;
                        match (
                            key_access(Seen::Consent {
                                missing: missing.is_some(),
                            }),
                            missing,
                        ) {
                            (Step::KeepFailure, Some((services, consent_url))) => {
                                return Err(CredentialError::MissingConsent {
                                    services,
                                    consent_url,
                                }
                                .into())
                            }
                            (Step::Prepare, None) => {}
                            _ => return Err(unavailable().into()),
                        }
                    }
                    (Step::Prepare, _) => {}
                    _ => return Err(unavailable().into()),
                }
                self.prepare_once(sandbox, operation_id, &token, &scope)
                    .await
            }
            .await;
            let check = key_access(Seen::Offer {
                usage,
                auth: auth.is_some(),
            });
            let offered = match (check, auth) {
                (Step::CheckSwitch, Some(auth)) => auth.key_access_offered(),
                (Step::Off, _) => false,
                _ => return Err(unavailable()),
            };
            let (problem, error) = match attempt {
                Ok(result) => break result,
                Err(PreparationError::Credential(error)) => {
                    let problem = match &error {
                        CredentialError::MissingConsent { .. } => KeyFailure::MissingConsent,
                        CredentialError::ServiceNotGranted(_) => KeyFailure::Service,
                        _ => KeyFailure::Other,
                    };
                    (problem, error)
                }
                Err(PreparationError::Issuer(KeyIssuerError::Refused(status))) => (
                    KeyFailure::Refused(status),
                    credential_http_refusal(status, source == Step::MaintenanceOwner),
                ),
                Err(PreparationError::Issuer(error)) => (KeyFailure::Other, classify_issuer(error)),
            };
            let connection = scope.connection.as_ref();
            let mut action = key_access(Seen::Failure {
                usage,
                problem,
                renewed,
                selected: connection.is_some(),
                offered,
            });
            if action == Step::CheckScope {
                let Some(connection) = connection else {
                    return Err(unavailable());
                };
                let exact = ServiceId::new(&connection.connection_id);
                let scope = self
                    .issuer
                    .confirm_service_scope(&sandbox.owner, token.expose(), &[exact])
                    .await;
                let status = match scope {
                    Err(KeyIssuerError::Refused(status)) => Some(status),
                    _ => None,
                };
                action = key_access(Seen::Scope(status));
            }
            let original = match action {
                Step::KeepFailure => return Err(error),
                Step::Renew => None,
                Step::Unauthorized => {
                    match key_access(Seen::Unauthorized { confirmed }) {
                        Step::ConfirmOffer => {
                            confirmed = Box::pin(confirmed_offer(grant, auth)).await?
                        }
                        Step::Offered => {}
                        _ => return Err(unavailable()),
                    }
                    match key_step(confirmed, Some(401), renewed) {
                        KeyStep::Existing => return Err(error),
                        KeyStep::Wait => return Err(CredentialError::WaitingForAccess),
                        KeyStep::Renew => Some(error),
                    }
                }
                _ => return Err(unavailable()),
            };
            renewed = true;
            let owner_auth = auth.ok_or_else(unavailable)?;
            let next = owner_auth
                .renew_refused_credential(&sandbox.owner, &token)
                .await
                .map_err(|_| CredentialError::Unavailable("owner renewal unavailable".into()))?;
            let action = key_access(Seen::Renewed {
                off: owner_auth.key_access_off(),
                original: original.is_some(),
                live: next.is_some(),
                confirmed,
            });
            match (action, original, next) {
                (Step::KeepFailure, Some(failure), _) => return Err(failure),
                (Step::MissingAuthority, None, None) => return Err(missing()),
                (Step::RetryPreparation, _, Some(live)) => token = live,
                (Step::Wait, _, None) => return Err(CredentialError::WaitingForAccess),
                (Step::ConfirmOffer, _, None) => {
                    return Err(absent(Box::pin(confirmed_offer(grant, auth)).await?, true))
                }
                _ => return Err(unavailable()),
            }
        };
        let owner_authority = self.issuance_owner_authority(sandbox, &token).await;
        let action = key_access(Seen::Finish {
            expired: expired_api_approval.is_some(),
        });
        match (action, expired_api_approval) {
            (Step::RequireScope, Some(approval)) => {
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
            (Step::Ready, None) => {}
            _ => return Err(unavailable()),
        }
        Ok((
            token,
            admitted_fingerprint,
            prepared,
            github_route,
            owner_authority,
        ))
    }

    // formal: blocked — Verify the selected connection before issuer preparation and check the route before and after adding repository scope. | async, HTTP | Decided by consent_targets::key_scope and access_gap::key_access and runtime::GithubCredentialRoute::is_valid. | sandbox::credential::tests::legacy_admission_tests::a_refused_selected_connection_stops_before_scope_preparation_and_dispatch
    async fn prepare_once(
        &self,
        sandbox: &Sandbox,
        operation_id: &str,
        token: &SecretValue,
        scope: &owner_tokens::CredentialKeyScope<'_>,
    ) -> Result<(PreparedMint, Option<layer3_adapter::GithubCredentialRoute>), PreparationError>
    {
        use crate::trigger::{GitHubRepositoryNeed, GITHUB_SERVICE};
        use layer2_core::sandbox::RepositoryCredentialRequirement;
        use layer2_core::trigger_domain::ServiceConnectionError;
        use layer3_adapter::GithubRepositoryScopeNeed;

        let services = &scope.services;
        let selection = scope.connection.as_ref();
        let initial = sandbox.credential.source.initial_connection();
        let action = key_access(Seen::Selection {
            effective: selection.map(|row| (row.service.as_str(), row.connection_id.as_str())),
            github: GITHUB_SERVICE,
            broker: self.exact_connections.is_some(),
            initial: initial.map(|row| {
                (
                    row.selection.service.as_str(),
                    row.selection.connection_id.as_str(),
                    match row.requirement {
                        RepositoryCredentialRequirement::PublicRepositoryWrite => {
                            RepositoryNeed::PublicWrite
                        }
                        RepositoryCredentialRequirement::PrivateRepositoryRead => {
                            RepositoryNeed::PrivateRead
                        }
                    },
                )
            }),
        });
        let (selection, broker, need) = match (action, selection, self.exact_connections.as_ref()) {
            (Step::Prepare, None, _) => {
                let prepared = self
                    .issuer
                    .prepare_mint(operation_id, &sandbox.owner, token.expose(), services)
                    .await?;
                return Ok((prepared, None));
            }
            (Step::Unsupported, Some(_), _) => {
                return Err(CredentialError::Security(
                    "unsupported service connection selection".into(),
                )
                .into())
            }
            (Step::Verify(need), Some(selection), Some(broker)) => (selection, broker, need),
            _ => {
                return Err(CredentialError::Unavailable(
                    "selected connection issuance is unavailable".into(),
                )
                .into())
            }
        };
        let proof = match need {
            Some(need) => {
                let requested = match need {
                    RepositoryNeed::PublicWrite => GitHubRepositoryNeed::PublicRepositoryWrite,
                    RepositoryNeed::PrivateRead => GitHubRepositoryNeed::PrivateRepositoryRead,
                };
                broker
                    .verify_github_token_for(token, &selection.connection_id, requested)
                    .await
            }
            None => {
                broker
                    .verify_github_repo_token(token, &selection.connection_id)
                    .await
            }
        }
        .map_err(|error| {
            let action = key_access(Seen::Broker {
                refused: matches!(error, ServiceConnectionError::Refused),
                absent: matches!(error, ServiceConnectionError::NotFound),
            });
            match action {
                Step::ServiceNotGranted => {
                    CredentialError::ServiceNotGranted(selection.service.clone())
                }
                _ => CredentialError::Unavailable(
                    "selected GitHub connection could not be verified".into(),
                ),
            }
        })?;
        let (prepared, mut route) = self
            .issuer
            .prepare_mint_with_connection(
                operation_id,
                &sandbox.owner,
                token.expose(),
                services,
                (&ServiceId::new(GITHUB_SERVICE), proof.id()),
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
                    match key_access(Seen::Route {
                        valid: route.is_valid(),
                        attached: false,
                    }) {
                        Step::Ready => Ok(route),
                        Step::InvalidRoute => Err(KeyIssuerError::UnexpectedAuthority),
                        _ => Err(KeyIssuerError::Unavailable(
                            "selected connection issuance is unavailable".into(),
                        )),
                    }
                },
            )
            .await?;
        match (need, initial) {
            (Some(need), Some(initial)) => {
                route.repository_scope = Some(layer3_adapter::GithubRepositoryScope {
                    repository: initial.repository.clone(),
                    required_scope: match need {
                        RepositoryNeed::PublicWrite => GithubRepositoryScopeNeed::PublicRepo,
                        RepositoryNeed::PrivateRead => GithubRepositoryScopeNeed::Repo,
                    },
                    manage_url: proof.manage_url,
                });
                match key_access(Seen::Route {
                    valid: route.is_valid(),
                    attached: true,
                }) {
                    Step::Ready => {}
                    Step::InvalidRepository => {
                        return Err(CredentialError::Security(
                            "GitHub repository scope authority is invalid".into(),
                        )
                        .into())
                    }
                    _ => return Err(unavailable().into()),
                }
            }
            (None, _) => {}
            _ => return Err(unavailable().into()),
        }
        Ok((prepared, Some(route)))
    }
}
