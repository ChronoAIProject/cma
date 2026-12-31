use super::*;
use crate::service_consent_rules::{
    bounded_confirmed_grant, confirmed_grant_covers_service, confirmed_grant_payload,
    consent_body_can_append, consent_fields_are_valid, consent_for_services, consent_http_plan,
    consent_is_live, consent_is_unsupported_client, consent_json_status, consent_list_contains,
    consent_redirect_is_allowed, incremental_consent_scope, introspection_identity_matches,
    introspection_is_current, missing_service_mask, provider_issuer_matches,
    provider_service_is_routable, provider_url_is_pinned, retirement_fields, retirement_millis,
    select_client_consent, select_provider_service, ClientConsent, ConsentExpiry, ConsentHttp,
    ConsentRead as ConsentEvidence, LiveConsentScope, ProviderServiceKey, ProviderUrl,
};
use crate::service_evidence_rules::discovery_endpoint_plan;
use serde::de::DeserializeOwned;

pub(super) fn unavailable() -> StoreError {
    StoreError::Unavailable("service authorization evidence is unavailable".into())
}

// formal: core — Read the reqwest response and decode the actual JSON body only on the proved success class. | service_consent_rules::consent_json_status
pub(super) async fn read<T: DeserializeOwned>(
    request: reqwest::RequestBuilder,
) -> Result<T, StoreError> {
    let (status, bytes) = response(request).await?;
    if !consent_json_status(status.as_u16()) {
        return Err(unavailable());
    }
    serde_json::from_slice(&bytes).map_err(|_| unavailable())
}

// formal: core — Stream reqwest chunks while the proved body budget permits the actual next chunk. | service_consent_rules::consent_body_can_append
async fn response(
    request: reqwest::RequestBuilder,
) -> Result<(reqwest::StatusCode, Vec<u8>), StoreError> {
    let mut response = request.send().await.map_err(|_| unavailable())?;
    let status = response.status();
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| unavailable())? {
        if !consent_body_can_append(bytes.len(), chunk.len()) {
            return Err(unavailable());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok((status, bytes))
}

pub(super) type ConsentRead = ConsentEvidence<Consent>;

impl ConsentRead {
    // formal: core — Select the original available consent before computing the service difference. | service_consent_rules::consent_for_services
    pub(super) fn requested(
        &self,
        services: &BTreeMap<ServiceId, Service>,
    ) -> Result<BTreeSet<ServiceId>, StoreError> {
        missing(consent_for_services(self), services)
    }

    // formal: core — Carry the original consent variant, observed expiry and exact scope into the incremental request rule. | service_consent_rules::incremental_consent_scope
    pub(super) fn incremental_scope(&self) -> Result<Option<&str>, StoreError> {
        let observed = match self {
            Self::Available(grant) => ConsentEvidence::Available(
                grant
                    .as_ref()
                    .map(|grant| Ok::<_, StoreError>((grant.scopes.as_str(), grant.live()?)))
                    .transpose()?,
            ),
            Self::UnsupportedCredential => ConsentEvidence::UnsupportedCredential,
        };
        Ok(incremental_consent_scope(&observed))
    }
}

// formal: core — Apply consent_http_plan and consent_is_unsupported_client before selecting by the actual client IDs. Validate the selected original row only. | service_consent_rules::select_client_consent
pub(super) async fn read_consent(
    request: reqwest::RequestBuilder,
    client: &str,
) -> Result<ConsentRead, StoreError> {
    let (status, bytes) = response(request).await?;
    match consent_http_plan(status.as_u16()) {
        ConsentHttp::InspectForbidden => {
            let error: serde_json::Value =
                serde_json::from_slice(&bytes).map_err(|_| unavailable())?;
            if consent_is_unsupported_client(
                error["error"].as_str(),
                error["error_code"].as_u64(),
                error["details"]["reason"].as_str(),
                error["details"]["credential_type"].as_str(),
            ) {
                return Ok(ConsentRead::UnsupportedCredential);
            }
            return Err(unavailable());
        }
        ConsentHttp::Unavailable => return Err(unavailable()),
        ConsentHttp::Listing => {}
    }
    let listing: Consents = serde_json::from_slice(&bytes).map_err(|_| unavailable())?;
    let clients = listing
        .consents
        .iter()
        .map(|row| row.client_id.as_str())
        .collect::<Vec<_>>();
    let consent = match select_client_consent(&clients, client) {
        ClientConsent::Absent => None,
        ClientConsent::Selected(index) => Some(
            listing
                .consents
                .into_iter()
                .nth(index)
                .ok_or_else(unavailable)?,
        ),
        ClientConsent::Ambiguous { .. } => return Err(unavailable()),
    };
    if let Some(consent) = &consent {
        consent.validate()?;
    }
    Ok(ConsentRead::Available(consent))
}

#[derive(Deserialize)]
pub(super) struct Discovery {
    issuer: String,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    pub introspection_endpoint: String,
}
impl Discovery {
    // formal: core — Check the issuer, then apply the proved endpoint and origin pairs in order. | service_evidence_rules::discovery_endpoint_plan
    pub fn validate(
        &self,
        issuer: &Url,
        api_origin: &Url,
        browser_origin: &Url,
    ) -> Result<(), StoreError> {
        let reported = Url::parse(&self.issuer).ok();
        if !provider_issuer_matches(reported.as_ref().map(Url::as_str), issuer.as_str()) {
            return Err(unavailable());
        }
        for (endpoint, origin) in discovery_endpoint_plan(
            &self.authorization_endpoint,
            &self.token_endpoint,
            &self.introspection_endpoint,
            browser_origin,
            api_origin,
        ) {
            let url = Url::parse(endpoint).map_err(|_| unavailable())?;
            let actual = url.origin().ascii_serialization();
            let expected = origin.origin().ascii_serialization();
            let url = ProviderUrl {
                origin: &actual,
                username: url.username(),
                password: url.password(),
                query: url.query(),
                fragment: url.fragment(),
            };
            if !provider_url_is_pinned(&url, &expected) {
                return Err(unavailable());
            }
        }
        Ok(())
    }
}

#[derive(Deserialize)]
pub(super) struct Consents {
    pub consents: Vec<Consent>,
}
#[derive(Deserialize)]
pub(super) struct Consent {
    pub id: Option<String>,
    pub granted_at: Option<String>,
    pub client_id: String,
    pub scopes: String,
    pub allow_all_services: bool,
    pub allowed_service_ids: BTreeSet<String>,
    pub legacy_unrestricted: bool,
    pub expires_at: Option<String>,
}
impl Consent {
    // formal: core — Apply retirement_fields, the strict expiry and exact proxy scope rules before parsing the grant UUID and timestamp. | service_consent_rules::retirement_millis
    pub fn retirement_authority_version(
        &self,
    ) -> Result<Option<RetirementAuthorityVersion>, StoreError> {
        let Some((id, granted_at)) = retirement_fields(
            self.id.as_deref(),
            self.granted_at.as_deref(),
            self.legacy_unrestricted,
        ) else {
            return Ok(None);
        };
        if !self.live()? {
            return Ok(None);
        }
        let scope_words = self.scopes.split_whitespace().collect::<Vec<_>>();
        if !consent_list_contains(&scope_words, "proxy") {
            return Ok(None);
        }
        let grant = uuid::Uuid::parse_str(id)
            .map_err(|_| unavailable())?
            .into_bytes();
        let parsed = bson::DateTime::parse_rfc3339_str(granted_at)
            .ok()
            .map(|stamp| stamp.timestamp_millis());
        let granted_at_ms = retirement_millis(parsed).ok_or_else(unavailable)?;
        use sha2::{Digest, Sha256};
        let scopes = scope_words.into_iter().collect::<BTreeSet<_>>();
        let scope = serde_json::to_vec(&(
            &self.client_id,
            scopes,
            self.allow_all_services,
            &self.allowed_service_ids,
        ))
        .map_err(|_| unavailable())?;
        Ok(Some(RetirementAuthorityVersion {
            grant,
            scope: Sha256::digest(scope).into(),
            granted_at_ms,
            token_generation: None,
        }))
    }

    // formal: core — Read the provider UUID parse outcomes and raw scope, then use the original expiry observation. | service_consent_rules::consent_fields_are_valid
    pub fn validate(&self) -> Result<(), StoreError> {
        let ids = self
            .allowed_service_ids
            .iter()
            .map(|id| uuid::Uuid::parse_str(id).ok().map(|id| id.as_u128()))
            .collect::<Vec<_>>();
        if !consent_fields_are_valid(&ids, &self.scopes) {
            return Err(unavailable());
        }
        self.live().map(|_| ())
    }
    // formal: core — Observe the system clock and parse the original optional RFC3339 expiry before checking its strict deadline. | service_consent_rules::consent_is_live
    pub fn live(&self) -> Result<bool, StoreError> {
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_err(|_| unavailable())?
            .as_secs();
        let expiry = match &self.expires_at {
            None => ConsentExpiry::Omitted,
            Some(expiry) => match layer2_core::seconds_from_rfc3339(expiry) {
                Some(parsed) => ConsentExpiry::Parsed(parsed),
                None => ConsentExpiry::Malformed,
            },
        };
        consent_is_live(expiry, now).ok_or_else(unavailable)
    }
}
#[derive(Deserialize)]
pub(super) struct Services {
    pub services: Vec<Service>,
}
#[derive(Clone, Deserialize)]
pub(super) struct Service {
    pub id: String,
    pub slug: String,
    pub resource_uri: String,
    pub is_active: bool,
    pub credential_source: CredentialSource,
}
#[derive(Clone, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(super) enum CredentialSource {
    Personal,
    Org { allowed: bool },
}

// formal: core — Select the unique original provider row and use provider_service_is_routable before returning it under the original requested key. | service_consent_rules::select_provider_service
pub(super) fn resolve(
    required: &BTreeSet<ServiceId>,
    rows: Vec<Service>,
    api_origin: &Url,
) -> Result<BTreeMap<ServiceId, Service>, StoreError> {
    let origin = api_origin.origin().ascii_serialization();
    let keys = rows
        .iter()
        .map(|row| ProviderServiceKey {
            id: &row.id,
            slug: &row.slug,
        })
        .collect::<Vec<_>>();
    let mut resolved = BTreeMap::new();
    for id in required {
        let index = select_provider_service(&keys, id.as_str()).ok_or_else(unavailable)?;
        let row = &rows[index];
        let resource = Url::parse(&row.resource_uri).map_err(|_| unavailable())?;
        let actual = resource.origin().ascii_serialization();
        let url = ProviderUrl {
            origin: &actual,
            username: resource.username(),
            password: resource.password(),
            query: resource.query(),
            fragment: resource.fragment(),
        };
        let provider_id = uuid::Uuid::parse_str(&row.id).ok().map(|id| id.as_u128());
        let organization_allowed = match row.credential_source {
            CredentialSource::Personal => None,
            CredentialSource::Org { allowed } => Some(allowed),
        };
        if !provider_service_is_routable(
            row.is_active,
            organization_allowed,
            provider_id,
            &url,
            &origin,
            &row.slug,
            &row.resource_uri,
        ) {
            return Err(unavailable());
        }
        resolved.insert(id.clone(), row.clone());
    }
    Ok(resolved)
}

// formal: core — Observe which consent is still live and apply the ordered plan over the actual provider IDs. | service_consent_rules::missing_service_mask
pub(super) fn missing(
    consent: Option<&Consent>,
    services: &BTreeMap<ServiceId, Service>,
) -> Result<BTreeSet<ServiceId>, StoreError> {
    let grant = match consent {
        Some(grant) if grant.live()? => Some(grant),
        _ => None,
    };
    let (scope_words, allowed_ids) = match grant {
        Some(grant) => (
            grant.scopes.split_whitespace().collect::<Vec<_>>(),
            grant
                .allowed_service_ids
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
        ),
        None => (Vec::new(), Vec::new()),
    };
    let scope = grant.map(|grant| LiveConsentScope {
        legacy_unrestricted: grant.legacy_unrestricted,
        scope_words: &scope_words,
        allow_all_services: grant.allow_all_services,
        allowed_service_ids: &allowed_ids,
    });
    let provider_ids = services
        .values()
        .map(|row| row.id.as_str())
        .collect::<Vec<_>>();
    let missing = missing_service_mask(scope.as_ref(), &provider_ids).ok_or_else(unavailable)?;
    Ok(services
        .keys()
        .zip(missing)
        .filter(|(_, missing)| *missing)
        .map(|(id, _)| id.clone())
        .collect())
}

// formal: core — Pass URL parser observations and the original configured tuple origins to the exact callback rule. | service_consent_rules::consent_redirect_is_allowed
pub(super) fn redirect_allowed(auth: &AuthState, redirect: &str) -> bool {
    let Ok(url) = Url::parse(redirect) else {
        return false;
    };
    let actual = url.origin().ascii_serialization();
    let configured = auth
        .browser_origins
        .iter()
        .filter_map(|value| {
            Url::parse(value)
                .ok()
                .map(|url| url.origin().ascii_serialization())
        })
        .collect::<Vec<_>>();
    let origins = configured.iter().map(String::as_str).collect::<Vec<_>>();
    let components = ProviderUrl {
        origin: &actual,
        username: url.username(),
        password: url.password(),
        query: url.query(),
        fragment: url.fragment(),
    };
    consent_redirect_is_allowed(url.scheme(), url.path(), &components, &origins)
}

#[derive(Deserialize)]
pub(super) struct Token {
    pub access_token: String,
}
#[derive(Deserialize)]
pub(super) struct Introspection {
    active: bool,
    sub: Option<String>,
    client_id: Option<String>,
    iss: Option<String>,
    token_type: Option<String>,
    exp: Option<u64>,
    scope: Option<String>,
    resource: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct ServiceGrant {
    allowed_service_ids: Option<Vec<uuid::Uuid>>,
}

// formal: core — Split the observed token and decode the actual segment selected by the shape and size rule. | service_consent_rules::confirmed_grant_payload
fn read_confirmed_service_grant(value: &SecretValue) -> Result<ServiceGrant, StoreError> {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};

    let mut parts = value.expose().split('.');
    let payload = confirmed_grant_payload(parts.next(), parts.next(), parts.next(), parts.next())
        .ok_or_else(unavailable)?;
    let bytes = URL_SAFE_NO_PAD.decode(payload).map_err(|_| unavailable())?;
    serde_json::from_slice(&bytes).map_err(|_| unavailable())
}

impl Introspection {
    // formal: core — Check the exact ASCII scope token, bound both observed lists, then compare the actual provider UUID and resource URI. | service_consent_rules::confirmed_grant_covers_service
    pub(super) fn missing_from_grant(
        &self,
        value: &SecretValue,
        services: &BTreeMap<ServiceId, Service>,
    ) -> Result<BTreeSet<ServiceId>, StoreError> {
        let scopes = self
            .scope
            .iter()
            .flat_map(|scope| scope.split_ascii_whitespace())
            .collect::<Vec<_>>();
        if !consent_list_contains(&scopes, "proxy") {
            return Ok(services.keys().cloned().collect());
        }
        // The caller already introspected this exact access token with the pinned provider.
        let grant = read_confirmed_service_grant(value)?;
        let (ids, resources) = bounded_confirmed_grant(
            grant.allowed_service_ids.as_deref(),
            self.resource.as_deref(),
        )
        .ok_or_else(unavailable)?;
        let ids = ids.iter().map(uuid::Uuid::as_u128).collect::<Vec<_>>();
        let resources = resources.iter().map(String::as_str).collect::<Vec<_>>();
        let mut missing = BTreeSet::new();
        for (requested, service) in services {
            let id = uuid::Uuid::parse_str(&service.id)
                .ok()
                .map(|id| id.as_u128());
            if !confirmed_grant_covers_service(id, &service.resource_uri, &ids, &resources) {
                missing.insert(requested.clone());
            }
        }
        Ok(missing)
    }

    // formal: core — Authenticate the original introspection fields before observing the clock and applying the strict expiry. | service_consent_rules::introspection_identity_matches
    pub fn matches(&self, issuer: &Url, client: &str, subject: &SubjectId) -> bool {
        let reported = self.iss.as_deref().and_then(|value| Url::parse(value).ok());
        // NyxID omits client_id for ordinary OAuth tokens. The code was
        // exchanged with this client and its exact redirect/PKCE binding.
        if !introspection_identity_matches(
            self.active,
            self.sub.as_deref(),
            subject.as_str(),
            self.client_id.as_deref(),
            client,
            self.token_type.as_deref(),
            reported.as_ref().map(Url::as_str),
            issuer.as_str(),
        ) {
            return false;
        }
        let now = self
            .exp
            .and_then(|_| {
                SystemTime::now()
                    .duration_since(SystemTime::UNIX_EPOCH)
                    .ok()
            })
            .map(|elapsed| elapsed.as_secs());
        introspection_is_current(self.exp, now)
    }
}
