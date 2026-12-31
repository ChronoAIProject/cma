//! NyxID consent evidence belongs to the retained human and this OAuth client.
use super::*;
use std::collections::BTreeMap;

mod protocol;
#[cfg(test)]
mod selection_tests;
use protocol::{ConsentRead, Discovery, Service};

pub(super) struct Nyxid {
    issuer: Url,
    api_origin: Url,
    browser_origin: Url,
    management_url: Url,
}

impl Nyxid {
    pub(super) fn new(
        auth: &AuthState,
        config: &crate::service_config::ServiceAuthorizationConfig,
    ) -> Option<Self> {
        let browser = Url::parse(&auth.nyxid_public_url).ok()?;
        if browser.scheme() != "https"
            || !browser.username().is_empty()
            || browser.password().is_some()
            || browser.path() != "/"
            || browser.query().is_some()
            || browser.fragment().is_some()
        {
            return None;
        }
        Some(Self {
            issuer: config.issuer.clone(),
            api_origin: config.api_origin.clone(),
            management_url: browser.join("settings/consents").ok()?,
            browser_origin: browser,
        })
    }

    fn client<'a>(&self, auth: &'a AuthState) -> Result<(&'a str, &'a str, &'a str), StoreError> {
        match &auth.mode {
            AuthMode::Provider {
                base_url,
                client_id,
                client_secret,
                ..
            } => Ok((base_url.trim_end_matches('/'), client_id, client_secret)),
            _ => Err(protocol::unavailable()),
        }
    }

    async fn discovery(&self, auth: &AuthState) -> Result<Discovery, StoreError> {
        let (base, _, _) = self.client(auth)?;
        let value: Discovery = protocol::read(
            auth.http
                .get(format!("{base}/.well-known/openid-configuration")),
        )
        .await?;
        value.validate(&self.issuer, &self.api_origin, &self.browser_origin)?;
        Ok(value)
    }

    async fn token(
        &self,
        auth: &AuthState,
        subject: &SubjectId,
    ) -> Result<SecretValue, StoreError> {
        auth.actor_token_fenced(subject, None)
            .await
            .map_err(|_| protocol::unavailable())
    }

    async fn consent(
        &self,
        auth: &AuthState,
        token: &SecretValue,
    ) -> Result<ConsentRead, StoreError> {
        let (base, client, _) = self.client(auth)?;
        protocol::read_consent(
            auth.http
                .get(format!("{base}/api/v1/users/me/consents"))
                .bearer_auth(token.expose()),
            client,
        )
        .await
    }

    async fn evidence(
        &self,
        auth: &AuthState,
        intent: &RecoveryIntent,
    ) -> Result<(ConsentRead, BTreeMap<ServiceId, Service>), StoreError> {
        let token = self.token(auth, &intent.subject).await?;
        self.evidence_with_token(auth, intent, &token).await
    }

    async fn evidence_with_token(
        &self,
        auth: &AuthState,
        intent: &RecoveryIntent,
        token: &SecretValue,
    ) -> Result<(ConsentRead, BTreeMap<ServiceId, Service>), StoreError> {
        if intent.issuer != self.issuer.as_str() {
            return Err(protocol::unavailable());
        }
        self.scope_evidence(auth, &intent.required, token).await
    }

    async fn scope_evidence(
        &self,
        auth: &AuthState,
        required: &BTreeSet<ServiceId>,
        token: &SecretValue,
    ) -> Result<(ConsentRead, BTreeMap<ServiceId, Service>), StoreError> {
        if required.len() > 100 {
            return Err(protocol::unavailable());
        }
        let (base, _, _) = self.client(auth)?;
        let consent = self.consent(auth, token).await?;
        let services: protocol::Services = protocol::read(
            auth.http
                .get(format!("{base}/api/v1/user-services"))
                .bearer_auth(token.expose()),
        )
        .await?;
        Ok((
            consent,
            protocol::resolve(required, services.services, &self.api_origin)?,
        ))
    }
}

// formal: core — Read consent from the configured provider and keep only its observed evidence. | renewal_consent_observation_rule
async fn renewal_consent(
    auth: &AuthState,
    token: &str,
) -> Result<Option<protocol::Consent>, StoreError> {
    let AuthMode::Provider {
        base_url,
        client_id,
        ..
    } = &auth.mode
    else {
        return Ok(None);
    };
    let base = base_url.trim_end_matches('/');
    let observation = match protocol::read_consent(
        auth.http
            .get(format!("{base}/api/v1/users/me/consents"))
            .bearer_auth(token),
        client_id,
    )
    .await?
    {
        ConsentRead::Available(consent) => Ok(consent),
        ConsentRead::UnsupportedCredential => Err(()),
    };
    Ok(super::super::owner_renewal_rules::observed_renewal_consent(
        observation,
    ))
}

// formal: no decision — Project the grant ID from the provider's validated consent version.
pub(super) async fn approval_consent_id(
    auth: &AuthState,
    token: &str,
) -> Result<Option<[u8; 16]>, StoreError> {
    let Some(consent) = renewal_consent(auth, token).await? else {
        return Ok(None);
    };
    Ok(consent
        .retirement_authority_version()?
        .map(|version| version.grant))
}

/// Check the exact provider service IDs carried by an already prepared mint.
// formal: core — Read the provider's consent version and check every prepared service ID. | renewal_scope_coverage
pub(super) async fn renewal_grant(
    auth: &AuthState,
    token: &SecretValue,
    required: &BTreeSet<ServiceId>,
) -> Result<Option<RetirementAuthorityVersion>, StoreError> {
    let Some(consent) = renewal_consent(auth, token.expose()).await? else {
        return Ok(None);
    };
    let Some(version) = consent.retirement_authority_version()? else {
        return Ok(None);
    };
    let requested: Vec<_> = required.iter().map(ToString::to_string).collect();
    let allowed: Vec<_> = consent.allowed_service_ids.into_iter().collect();
    Ok(super::super::owner_renewal_rules::renewal_scope_covers(
        consent.allow_all_services,
        &requested,
        &allowed,
    )
    .then_some(version))
}

#[async_trait::async_trait]
impl GrantAuthority for Nyxid {
    fn issuer(&self) -> Option<&Url> {
        Some(&self.issuer)
    }

    fn authorization_origin(&self) -> Option<&Url> {
        Some(&self.browser_origin)
    }

    fn management_url(&self) -> Option<Url> {
        Some(self.management_url.clone())
    }

    async fn account(
        &self,
        auth: &AuthState,
        subject: &SubjectId,
    ) -> Result<Option<VerifiedAccountGrant>, StoreError> {
        self.discovery(auth).await?;
        let token = self.token(auth, subject).await?;
        self.read_account(auth, subject, &token).await
    }

    async fn account_with_token(
        &self,
        auth: &AuthState,
        subject: &SubjectId,
        token: &SecretValue,
    ) -> Result<Option<VerifiedAccountGrant>, StoreError> {
        self.discovery(auth).await?;
        self.read_account(auth, subject, token).await
    }

    async fn scope_with_token(
        &self,
        auth: &AuthState,
        required: &BTreeSet<ServiceId>,
        token: &SecretValue,
    ) -> Result<Option<ServiceScope>, StoreError> {
        self.discovery(auth).await?;
        let (consent, services) = self.scope_evidence(auth, required, token).await?;
        Ok(Some(scope(&consent, &services)?))
    }

    async fn retirement_authority_version(
        &self,
        auth: &AuthState,
        token: &SecretValue,
        required: &BTreeSet<ServiceId>,
    ) -> Result<Option<RetirementAuthorityVersion>, StoreError> {
        let ConsentRead::Available(Some(consent)) = self.consent(auth, token).await? else {
            return Ok(None);
        };
        let Some(version) = consent.retirement_authority_version()? else {
            return Ok(None);
        };
        if required.is_empty() {
            return Ok(Some(version));
        }
        let (base, _, _) = self.client(auth)?;
        let services: protocol::Services = protocol::read(
            auth.http
                .get(format!("{base}/api/v1/user-services"))
                .bearer_auth(token.expose()),
        )
        .await?;
        let services = protocol::resolve(required, services.services, &self.api_origin)?;
        Ok(protocol::missing(Some(&consent), &services)?
            .is_empty()
            .then_some(version))
    }

    async fn missing(
        &self,
        auth: &AuthState,
        intent: &RecoveryIntent,
    ) -> Result<Option<BTreeSet<ServiceId>>, StoreError> {
        let (consent, services) = self.evidence(auth, intent).await?;
        Ok(Some(consent.requested(&services)?))
    }

    async fn consent_url(
        &self,
        auth: &AuthState,
        intent: &RecoveryIntent,
        state: &str,
        s256_challenge: &str,
        reviewed: Option<&str>,
    ) -> Result<Option<Url>, StoreError> {
        let discovery = self.discovery(auth).await?;
        let (consent, services) = self.evidence(auth, intent).await?;
        if let Some(reviewed) = reviewed {
            let current = scope(&consent, &services)?;
            if current.confirmation(&intent.subject) != reviewed {
                return Ok(None);
            }
        }
        if consent.requested(&services)? != intent.requested
            || intent.requested.is_empty()
            || !protocol::redirect_allowed(auth, &intent.redirect_uri)
        {
            return Ok(None);
        }
        let (_, client, _) = self.client(auth)?;
        let mut url =
            Url::parse(&discovery.authorization_endpoint).map_err(|_| protocol::unavailable())?;
        let scope = consent.incremental_scope()?;
        {
            let mut query = url.query_pairs_mut();
            query.extend_pairs([
                ("response_type", "code"),
                ("client_id", client),
                ("redirect_uri", &intent.redirect_uri),
                ("state", state),
                ("code_challenge", s256_challenge),
                ("code_challenge_method", "S256"),
                ("prompt", "consent"),
            ]);
            if let Some(scope) = scope {
                query.append_pair("scope", scope);
                query.append_pair("service_access_mode", "incremental");
                query.append_pair("include_granted_scopes", "true");
                for id in &intent.requested {
                    query.append_pair("requested_service_ids", &services[id].id);
                }
            } else {
                query.append_pair("scope", "openid profile email roles proxy");
            }
            for id in &intent.requested {
                query.append_pair("resource", &services[id].resource_uri);
            }
        }
        Ok(Some(url))
    }

    async fn redeem(
        &self,
        auth: &AuthState,
        intent: &RecoveryIntent,
        code: &str,
        verifier: &SecretValue,
    ) -> Result<Option<ConsentIdentity>, StoreError> {
        if intent.issuer != self.issuer.as_str()
            || !protocol::redirect_allowed(auth, &intent.redirect_uri)
        {
            return Ok(None);
        }
        let discovery = self.discovery(auth).await?;
        let (base, client, secret) = self.client(auth)?;
        let endpoint = super::super::rebase(&discovery.token_endpoint, base)
            .map_err(|_| protocol::unavailable())?;
        let response: protocol::Token = protocol::read(auth.http.post(endpoint).form(&[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("client_id", client),
            ("client_secret", secret),
            ("redirect_uri", intent.redirect_uri.as_str()),
            ("code_verifier", verifier.expose()),
        ]))
        .await?;
        let token = SecretValue::new(response.access_token);
        if token.expose().is_empty() || token.expose().len() > 64 * 1024 {
            return Ok(None);
        }
        let endpoint = super::super::rebase(&discovery.introspection_endpoint, base)
            .map_err(|_| protocol::unavailable())?;
        let verified: protocol::Introspection = protocol::read(auth.http.post(endpoint).form(&[
            ("token", token.expose()),
            ("token_type_hint", "access_token"),
            ("client_id", client),
            ("client_secret", secret),
        ]))
        .await?;
        if !verified.matches(&self.issuer, client, &intent.subject) {
            return Ok(None);
        }
        let (grant, services) = self.evidence_with_token(auth, intent, &token).await?;
        let missing = match grant {
            ConsentRead::Available(Some(grant)) => protocol::missing(Some(&grant), &services)?,
            ConsentRead::Available(None) => return Ok(None),
            ConsentRead::UnsupportedCredential => verified.missing_from_grant(&token, &services)?,
        };
        Ok(Some(ConsentIdentity {
            subject: intent.subject.clone(),
            issuer: intent.issuer.clone(),
            missing,
        }))
    }
}

impl Nyxid {
    async fn read_account(
        &self,
        auth: &AuthState,
        subject: &SubjectId,
        token: &SecretValue,
    ) -> Result<Option<VerifiedAccountGrant>, StoreError> {
        let ConsentRead::Available(consent) = self.consent(auth, token).await? else {
            return Ok(Some(VerifiedAccountGrant {
                subject: subject.clone(),
                status: GrantStatus::Unknown,
                management_credential_unsupported: true,
                management_url: Some(self.management_url.clone()),
            }));
        };
        let status = match consent {
            None => GrantStatus::NotGranted,
            Some(grant) if !grant.live()? => GrantStatus::Expired,
            Some(grant) if grant.legacy_unrestricted => return Ok(None),
            Some(grant) if grant.allow_all_services => GrantStatus::Authorized,
            Some(_) => GrantStatus::Partial,
        };
        Ok(Some(VerifiedAccountGrant {
            subject: subject.clone(),
            status,
            management_credential_unsupported: false,
            management_url: Some(self.management_url.clone()),
        }))
    }
}

fn scope(
    consent: &ConsentRead,
    services: &BTreeMap<ServiceId, Service>,
) -> Result<ServiceScope, StoreError> {
    Ok(ServiceScope {
        services: services
            .iter()
            .map(|(service, row)| (service.clone(), (row.id.clone(), row.slug.clone())))
            .collect(),
        missing: consent.requested(services)?,
        unsupported: matches!(consent, ConsentRead::UnsupportedCredential),
    })
}
