//! NyxID consent evidence belongs to the retained human and this OAuth client.
use super::*;
use crate::service_evidence_rules::{
    account_consent_evidence, consent_query_scope, credential_observation, evidence_issuer_matches,
    exact_requested_services, exchanged_token_is_bounded, management_root_is_allowed,
    provider_client, redemption_evidence, retire_for_complete_services,
    retirement_requires_service_evidence, reviewed_consent_matches, service_evidence_is_bounded,
    unsupported_scope, AccountEvidence, ProviderClient, RedemptionEvidence, ReportedGrant,
};
use std::collections::BTreeMap;

mod protocol;
use protocol::{ConsentRead, Discovery, Service};

pub(super) struct Nyxid {
    issuer: Url,
    api_origin: Url,
    browser_origin: Url,
    management_url: Url,
}

impl Nyxid {
    // formal: core — Apply the HTTPS root rule before constructing the pinned management endpoint. | service_evidence_rules::management_root_is_allowed
    pub(super) fn new(
        auth: &AuthState,
        config: &crate::service_config::ServiceAuthorizationConfig,
    ) -> Option<Self> {
        let browser = Url::parse(&auth.nyxid_public_url).ok()?;
        if !management_root_is_allowed(
            browser.scheme(),
            browser.path(),
            browser.username(),
            browser.password(),
            browser.query(),
            browser.fragment(),
        ) {
            return None;
        }
        Some(Self {
            issuer: config.issuer.clone(),
            api_origin: config.api_origin.clone(),
            management_url: browser.join("settings/consents").ok()?,
            browser_origin: browser,
        })
    }

    // formal: core — Apply the configured-provider and trailing-delimiter rule to the original credentials. | service_evidence_rules::provider_client
    fn client<'a>(&self, auth: &'a AuthState) -> Result<(&'a str, &'a str, &'a str), StoreError> {
        let configured = match &auth.mode {
            AuthMode::Provider {
                base_url,
                client_id,
                client_secret,
                ..
            } => Some(ProviderClient {
                base_url,
                client_id,
                client_secret,
            }),
            _ => None,
        };
        let plan = provider_client(configured).ok_or_else(protocol::unavailable)?;
        let base = plan
            .client
            .base_url
            .get(..plan.base_end)
            .ok_or_else(protocol::unavailable)?;
        Ok((base, plan.client.client_id, plan.client.client_secret))
    }

    // formal: core — Read discovery only with the original configured provider client, then validate the returned endpoints. | service_evidence_rules::provider_client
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

    // formal: core — Preserve the retained credential and apply the unavailable-evidence outcome to a failed read. | service_evidence_rules::credential_observation
    async fn token(
        &self,
        auth: &AuthState,
        subject: &SubjectId,
    ) -> Result<SecretValue, StoreError> {
        let observed = auth.actor_token_fenced(subject, None).await;
        credential_observation(observed).ok_or_else(protocol::unavailable)
    }

    // formal: core — Read consent for the exact configured client with the supplied token. | service_evidence_rules::provider_client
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

    // formal: core — Pin the exact requested issuer before reading consent and services. | service_evidence_rules::evidence_issuer_matches
    async fn evidence_with_token(
        &self,
        auth: &AuthState,
        intent: &RecoveryIntent,
        token: &SecretValue,
    ) -> Result<(ConsentRead, BTreeMap<ServiceId, Service>), StoreError> {
        if !evidence_issuer_matches(&intent.issuer, self.issuer.as_str()) {
            return Err(protocol::unavailable());
        }
        self.scope_evidence(auth, &intent.required, token).await
    }

    // formal: core — Apply the provider read bound before requesting the original consent and service evidence in order. | service_evidence_rules::service_evidence_is_bounded
    async fn scope_evidence(
        &self,
        auth: &AuthState,
        required: &BTreeSet<ServiceId>,
        token: &SecretValue,
    ) -> Result<(ConsentRead, BTreeMap<ServiceId, Service>), StoreError> {
        if !service_evidence_is_bounded(required.len()) {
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

#[async_trait::async_trait]
impl GrantAuthority for Nyxid {
    // formal: no decision — Return the retained provider issuer.
    fn issuer(&self) -> Option<&Url> {
        Some(&self.issuer)
    }

    // formal: no decision — Return the retained browser origin.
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

    // formal: core — Keep the original grant version only if every required service is covered. | service_evidence_rules::retire_for_complete_services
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
        if !retirement_requires_service_evidence(required.len()) {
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
        let missing = protocol::missing(Some(&consent), &services)?;
        Ok(retire_for_complete_services(version, missing.len()))
    }

    async fn missing(
        &self,
        auth: &AuthState,
        intent: &RecoveryIntent,
    ) -> Result<Option<BTreeSet<ServiceId>>, StoreError> {
        let (consent, services) = self.evidence(auth, intent).await?;
        Ok(Some(consent.requested(&services)?))
    }

    // formal: core — Compare the exact authoritatively missing request before selecting its callback and scopes. | service_evidence_rules::exact_requested_services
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
        let confirmation = reviewed
            .map(|_| scope(&consent, &services).map(|scope| scope.confirmation(&intent.subject)))
            .transpose()?;
        if !reviewed_consent_matches(reviewed, confirmation.as_deref()) {
            return Ok(None);
        }
        let missing = consent.requested(&services)?;
        let requested_keys = intent
            .requested
            .iter()
            .map(ServiceId::as_str)
            .collect::<Vec<_>>();
        let missing_keys = missing.iter().map(ServiceId::as_str).collect::<Vec<_>>();
        if !exact_requested_services(&requested_keys, &missing_keys)
            || !protocol::redirect_allowed(auth, &intent.redirect_uri)
        {
            return Ok(None);
        }
        let (_, client, _) = self.client(auth)?;
        let mut url =
            Url::parse(&discovery.authorization_endpoint).map_err(|_| protocol::unavailable())?;
        let scope = consent_query_scope(consent.incremental_scope()?);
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
            query.append_pair("scope", scope.scope);
            if scope.incremental {
                query.append_pair("service_access_mode", "incremental");
                query.append_pair("include_granted_scopes", "true");
                for id in &intent.requested {
                    query.append_pair("requested_service_ids", &services[id].id);
                }
            }
            for id in &intent.requested {
                query.append_pair("resource", &services[id].resource_uri);
            }
        }
        Ok(Some(url))
    }

    // formal: core — Require the exact issuer and redirect, then apply the exchange budget before introspection. | service_evidence_rules::exchanged_token_is_bounded
    async fn redeem(
        &self,
        auth: &AuthState,
        intent: &RecoveryIntent,
        code: &str,
        verifier: &SecretValue,
    ) -> Result<Option<ConsentIdentity>, StoreError> {
        if !evidence_issuer_matches(&intent.issuer, self.issuer.as_str())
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
        if !exchanged_token_is_bounded(token.expose()) {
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
        let missing = match redemption_evidence(&grant) {
            RedemptionEvidence::Listed(grant) => protocol::missing(Some(grant), &services)?,
            RedemptionEvidence::Absent => return Ok(None),
            RedemptionEvidence::ConfirmedToken => verified.missing_from_grant(&token, &services)?,
        };
        Ok(Some(ConsentIdentity {
            subject: intent.subject.clone(),
            issuer: intent.issuer.clone(),
            missing,
        }))
    }
}

impl Nyxid {
    // formal: core — Observe the actual consent and expiry before classifying the account response. | service_evidence_rules::account_consent_evidence
    async fn read_account(
        &self,
        auth: &AuthState,
        subject: &SubjectId,
        token: &SecretValue,
    ) -> Result<Option<VerifiedAccountGrant>, StoreError> {
        let observed = match self.consent(auth, token).await? {
            ConsentRead::UnsupportedCredential => ReportedGrant::Unsupported,
            ConsentRead::Available(None) => ReportedGrant::Missing,
            ConsentRead::Available(Some(grant)) => ReportedGrant::Listed {
                live: grant.live()?,
                legacy: grant.legacy_unrestricted,
                whole: grant.allow_all_services,
            },
        };
        let (status, management_credential_unsupported) = match account_consent_evidence(observed) {
            AccountEvidence::Unsupported => (GrantStatus::Unknown, true),
            AccountEvidence::NotGranted => (GrantStatus::NotGranted, false),
            AccountEvidence::Expired => (GrantStatus::Expired, false),
            AccountEvidence::Authorized => (GrantStatus::Authorized, false),
            AccountEvidence::Partial => (GrantStatus::Partial, false),
            AccountEvidence::Unavailable => return Ok(None),
        };
        Ok(Some(VerifiedAccountGrant {
            subject: subject.clone(),
            status,
            management_credential_unsupported,
            management_url: Some(self.management_url.clone()),
        }))
    }
}

// formal: core — Preserve observed service keys, missing services and the original unsupported response. | service_evidence_rules::unsupported_scope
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
        unsupported: unsupported_scope(consent),
    })
}
