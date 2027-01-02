//! Acquire one personal binding and its first short token from the issuer.
use std::time::{Duration, SystemTime};

use layer2_core::{StoreError, SubjectId};
use reqwest::{header, Method, Response, Url};
use serde::Deserialize;
use tokio::time::timeout;
use zeroize::Zeroizing;

use super::{proof, publish::Fetched};
use crate::{
    auth::{AuthMode, AuthState},
    person_access::{complete_access, fetch_answer, FetchAnswer},
    provider::identity_throttle::RetryAfter,
    AccessHandle, DurableSubjectTokens, SecretValue,
};

const LIMIT: usize = 16 * 1024;
const DEADLINE: Duration = Duration::from_secs(10);
const SCOPES: [&str; 5] = ["openid", "profile", "email", "roles", "proxy"];

pub(in crate::auth) enum Evidence<'a> {
    Identity(&'a str),
    Bearer(&'a str),
}

pub(super) struct Reply {
    pub answer: FetchAnswer,
    pub access: Option<Fetched>,
    pub consent_url: Option<String>,
    pub retry_after: Option<u64>,
}

impl Reply {
    // formal: no decision — Hold the provider's disposition without any credential.
    fn empty(answer: FetchAnswer) -> Self {
        Self {
            answer,
            access: None,
            consent_url: None,
            retry_after: None,
        }
    }
}

// formal: no decision — Construct the issuer URL before applying the transport origin.
fn endpoint(base: &str) -> Option<Url> {
    Url::parse(&format!("{}/oauth/bindings", base.trim_end_matches('/'))).ok()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProbeError {
    error: String,
}

impl AuthState {
    /// A failed credential read can ask directly even before the first background answer.
    // formal: core — Check a failed key preparation with an empty request unless a definite refusal is current. | access_gap::binding_offer
    pub async fn probe_key_access(&self) -> crate::access_gap::BindingOffer {
        if self.access_offer.off() {
            return crate::access_gap::BindingOffer::Off;
        }
        self.refresh_access_offer().await
    }

    // formal: core — An empty question confirms availability only through the exact missing-input response. | access_gap::binding_offer
    pub(super) async fn refresh_access_offer(&self) -> crate::access_gap::BindingOffer {
        use crate::access_gap::{binding_offer, BindingOffer};
        let AuthMode::Provider {
            base_url,
            client_id,
            client_secret,
            ..
        } = &self.mode
        else {
            return BindingOffer::Off;
        };
        let Some(url) = endpoint(base_url) else {
            return BindingOffer::Off;
        };
        let ask = async {
            let response = self
                .http
                .post(self.transport_url(url.as_str()))
                .basic_auth(client_id, Some(client_secret))
                .json(&serde_json::json!({}))
                .send()
                .await
                .ok()?;
            let status = response.status().as_u16();
            let code = if matches!(status, 400 | 403) {
                bounded(response).await.ok()?.and_then(|bytes| {
                    if bytes.trim_ascii_start().first() != Some(&b'{') {
                        return None;
                    }
                    serde_json::from_slice::<ProbeError>(&bytes)
                        .ok()
                        .map(|v| v.error)
                })
            } else {
                None
            };
            Some((status, code))
        };
        let Some((status, code)) = timeout(Duration::from_secs(2), ask).await.ok().flatten() else {
            return binding_offer(None, None);
        };
        let offer = binding_offer(Some(status), code.as_deref());
        if offer == BindingOffer::Offered {
            self.access_offer
                .record(crate::person_access::OfferState::Offered);
        } else {
            self.access_offer
                .observe(fetch_answer(status, code.as_deref(), false, None));
        }
        offer
    }
}

// formal: no decision — One best-effort authenticated DELETE carries a fresh signature from the displaced binding.
pub(super) async fn give_back(auth: &AuthState, handle: &AccessHandle) -> Result<(), StoreError> {
    let unavailable = || StoreError::Unavailable("cannot prepare binding return".into());
    let AuthMode::Provider {
        base_url,
        client_id,
        client_secret,
        ..
    } = &auth.mode
    else {
        return Err(unavailable());
    };
    let mut url = endpoint(base_url).ok_or_else(unavailable)?;
    let id = handle.binding_id.expose();
    if matches!(id, "" | "." | "..") || !id.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(StoreError::Malformed("invalid binding id".into()));
    }
    url.path_segments_mut().map_err(|_| unavailable())?.push(id);
    let signature = proof::sign(&handle.signing_key, &Method::DELETE, &url)?;
    let request = auth
        .http
        .delete(auth.transport_url(url.as_str()))
        .basic_auth(client_id, Some(client_secret))
        .header("DPoP", signature)
        .timeout(crate::auth::identity_retry::DEADLINE)
        .build()
        .map_err(|_| unavailable())?;
    let _ = auth.http.execute(request).await;
    Ok(())
}

// formal: core — Honor a recent provider-wide refusal before sending one fresh proof. | person_access::may_ask
pub(super) async fn ask(
    auth: &AuthState,
    subject: &SubjectId,
    evidence: Evidence<'_>,
    mark: String,
) -> Reply {
    if auth.access_offer.off() {
        return Reply::empty(FetchAnswer::NotOffered);
    }
    let reply = match timeout(DEADLINE, request(auth, evidence, mark)).await {
        Ok(Some((reply, unwanted))) => {
            if let Some(handle) = unwanted {
                let _ = auth.return_if_displaced(subject, &handle, None).await;
            }
            reply
        }
        _ => Reply::empty(FetchAnswer::Unclear),
    };
    auth.access_offer.observe(reply.answer);
    reply
}

// formal: core — Normalize the status and the complete bounded body before consulting the issuer answer rule. | person_access::fetch_answer
async fn request(
    auth: &AuthState,
    evidence: Evidence<'_>,
    mark: String,
) -> Option<(Reply, Option<AccessHandle>)> {
    let AuthMode::Provider {
        base_url,
        client_id,
        client_secret,
        ..
    } = &auth.mode
    else {
        return None;
    };
    let url = endpoint(base_url)?;
    let key = proof::generate_key().ok()?;
    let signature = proof::sign(&key, &Method::POST, &url).ok()?;
    let (subject_token_type, subject_token) = match evidence {
        Evidence::Identity(token) => (
            "urn:nyxid:params:oauth:token-type:identity-assertion",
            token,
        ),
        Evidence::Bearer(token) => ("urn:ietf:params:oauth:token-type:access_token", token),
    };
    let response = auth.http.post(auth.transport_url(url.as_str()))
        .basic_auth(client_id, Some(client_secret))
        .header("DPoP", signature)
        .json(&serde_json::json!({"subject_token_type":subject_token_type,"subject_token":subject_token}))
        .send().await.ok()?;
    let status = response.status().as_u16();
    let retry_after = RetryAfter::from_headers(response.headers()).seconds();
    if !matches!(status, 201 | 400 | 403 | 409) {
        let answer = fetch_answer(status, None, false, None);
        return Some((
            Reply {
                retry_after: Some(retry_after),
                ..Reply::empty(answer)
            },
            None,
        ));
    }
    let bytes = bounded(response).await.ok()??;
    if bytes.trim_ascii_start().first() != Some(&b'{') {
        return None;
    }
    if status == 201 {
        return decode_binding(&bytes, key, mark);
    }
    let guidance: Guidance = serde_json::from_slice(&bytes).ok()?;
    let consent_url = guidance.consent_url.filter(|link| consent_link(link));
    let answer = read_refusal(status, &bytes, consent_url.is_some())?;
    Some((
        Reply {
            consent_url,
            retry_after: Some(retry_after),
            ..Reply::empty(answer)
        },
        None,
    ))
}

#[derive(Deserialize)]
struct Guidance {
    consent_url: Option<String>,
}

#[derive(Deserialize)]
struct Refusal {
    error: String,
    binding_id: Option<serde::de::IgnoredAny>,
    access_token: Option<serde::de::IgnoredAny>,
    refresh_token: Option<serde::de::IgnoredAny>,
    token_type: Option<serde::de::IgnoredAny>,
    issued_token_type: Option<serde::de::IgnoredAny>,
    expires_in: Option<serde::de::IgnoredAny>,
}

// formal: core — Read the same non-null issuance fields on binding and renewal refusals. | access_offer::refusal_answer
pub(in crate::auth) fn read_refusal(status: u16, bytes: &[u8], link: bool) -> Option<FetchAnswer> {
    let body: Refusal = serde_json::from_slice(bytes).ok()?;
    crate::access_offer::refusal_answer(
        status,
        &body.error,
        crate::access_offer::IssuanceFields {
            binding_id: body.binding_id.is_some(),
            access_token: body.access_token.is_some(),
            refresh_token: body.refresh_token.is_some(),
            token_type: body.token_type.is_some(),
            issued_token_type: body.issued_token_type.is_some(),
            expires_in: body.expires_in.is_some(),
        },
        link,
    )
}

#[derive(Deserialize)]
struct Binding {
    binding_id: String,
}

#[derive(Deserialize)]
struct Issued {
    access_token: String,
    token_type: String,
    expires_in: u64,
    scope: String,
    services: Vec<String>,
    limited: Option<bool>,
    refresh_token: Option<serde::de::IgnoredAny>,
    #[serde(default, deserialize_with = "present")]
    error: bool,
}

// formal: no decision — Distinguish an explicit null error from an absent member.
fn present<'de, D: serde::Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    serde::de::IgnoredAny::deserialize(d).map(|_| true)
}

// formal: core — Decode the HTTP 201 JSON fields and normalize token bytes, scope names and service text. | person_access::complete_access
fn decode_binding(
    bytes: &[u8],
    key: SecretValue,
    mark: String,
) -> Option<(Reply, Option<AccessHandle>)> {
    let Binding { binding_id } = serde_json::from_slice(bytes).ok()?;
    if matches!(binding_id.as_str(), "" | "." | "..")
        || !binding_id.bytes().all(|b| b.is_ascii_graphic())
    {
        return None;
    }
    let handle = AccessHandle {
        binding_id: SecretValue::new(binding_id),
        signing_key: key,
    };
    let issued = serde_json::from_slice::<Issued>(bytes).ok();
    let limited = issued.as_ref().and_then(|body| body.limited);
    let complete = issued.as_ref().is_some_and(|body| {
        complete_access(
            body.error,
            body.refresh_token.is_some(),
            body.token_type.eq_ignore_ascii_case("Bearer"),
            body.expires_in,
            !body.access_token.is_empty()
                && body.access_token.bytes().all(|b| b.is_ascii_graphic()),
            body.scope.split(' ').count(),
            SCOPES.map(|scope| body.scope.split(' ').any(|s| s == scope)),
            body.services.iter().all(|id| !id.trim().is_empty()),
        )
    });
    let answer = fetch_answer(201, None, complete, limited);
    let mut reply = Reply::empty(answer);
    if answer != FetchAnswer::Fetched {
        return Some((reply, Some(handle)));
    }
    let issued = issued?;
    let expires_at = SystemTime::now().checked_add(Duration::from_secs(issued.expires_in))?;
    reply.access = Some(Fetched {
        mark,
        handle,
        tokens: DurableSubjectTokens {
            access_token: SecretValue::new(issued.access_token),
            refresh_token: None,
            expires_at: bson::DateTime::from_system_time(expires_at).to_system_time(),
        },
    });
    Some((reply, None))
}

// formal: no decision — Decode only complete, unpaginated provider objects into a bounded buffer.
async fn bounded(mut response: Response) -> Result<Option<Zeroizing<Vec<u8>>>, reqwest::Error> {
    if response.content_length().is_some_and(|n| n > LIMIT as u64)
        || response.headers().contains_key(header::CONTENT_RANGE)
        || response.headers().contains_key(header::LINK)
        || response
            .headers()
            .get(header::CONTENT_TYPE)
            .is_some_and(|v| {
                v.to_str()
                    .ok()
                    .is_none_or(|s| s.trim().to_ascii_lowercase().starts_with("multipart/"))
            })
    {
        return Ok(None);
    }
    let mut bytes = Zeroizing::new(Vec::with_capacity(LIMIT));
    while let Some(part) = response.chunk().await? {
        if bytes.len().saturating_add(part.len()) > LIMIT {
            return Ok(None);
        }
        bytes.extend_from_slice(&part);
    }
    Ok(Some(bytes))
}

// formal: no decision — Decode a bounded HTTPS URL with no user information, retaining its original bytes.
pub(super) fn consent_link(link: &str) -> bool {
    link.len() <= 2048
        && !link.chars().any(|c| c.is_control() || c.is_whitespace())
        && Url::parse(link).is_ok_and(|url| {
            url.scheme() == "https"
                && url.has_host()
                && url.username().is_empty()
                && url.password().is_none()
        })
}

impl AuthState {
    /// Retry local failures before erasing the signing key. A malformed row cannot be recovered.
    // formal: core — Distinguish a local failure from a missing binding, permanent damage or an attempted request. | person_access::after_return
    pub async fn return_access_for_erasure(
        &self,
        deletion: &layer2_core::account_deletion::AccountDeletion,
    ) -> Result<(), StoreError> {
        use crate::person_access::{after_return, ErasureReturn};
        let result = match self.store.erasure_binding(deletion).await {
            Ok(Some(handle)) => give_back(self, &handle).await.map(|()| true),
            Ok(None) => Ok(false),
            Err(error) => Err(error),
        };
        match after_return(
            matches!(result, Ok(false)),
            matches!(result, Ok(true)),
            matches!(result, Err(StoreError::Malformed(_))),
        ) {
            ErasureReturn::Continue => Ok(()),
            ErasureReturn::Warn => {
                tracing::warn!("Erasing undecodable subject access without a provider return");
                Ok(())
            }
            ErasureReturn::Retry => result.map(|_| ()),
        }
    }
}
