//! Acquire one personal binding and its first short token from the issuer.
use std::time::{Duration, SystemTime};

use layer2_core::{StoreError, SubjectId};
use reqwest::{header, Method, Response, Url};
use serde::Deserialize;
use tokio::time::timeout;
use zeroize::Zeroizing;

use super::{proof, publish::Fetched};
use crate::{
    access_publication::{
        publication, Action, Binding as Purpose, Issued as TokenFacts, Observation, Return,
    },
    auth::{AuthMode, AuthState},
    person_access::{fetch_answer, FetchAnswer},
    provider::identity_throttle::RetryAfter,
    AccessHandle, DurableSubjectTokens, SecretValue,
};

const LIMIT: usize = 16 * 1024;
const DEADLINE: Duration = Duration::from_secs(10);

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

// formal: blocked — Prepare a return before dispatch and count any dispatched DELETE as attempted. | async, HTTP | Decided by access_publication::publication and access_publication::binding_bytes_are_graphic. | auth::person_access::tests::erasure_retries_a_local_read_but_finishes_after_a_failed_delete
pub(super) async fn give_back(auth: &AuthState, handle: &AccessHandle) -> Result<(), StoreError> {
    let unavailable = || StoreError::Unavailable("cannot prepare binding return".into());
    let provider = match &auth.mode {
        AuthMode::Provider {
            base_url,
            client_id,
            client_secret,
            ..
        } => endpoint(base_url).map(|url| (url, client_id, client_secret)),
        _ => None,
    };
    let id = handle.binding_id.expose();
    let (mut url, client_id, client_secret) = match publication(Observation::Binding {
        id: id.as_bytes(),
        purpose: Purpose::Returning {
            endpoint: provider.is_some(),
        },
    }) {
        Action::PrepareReturn => provider.ok_or_else(unavailable)?,
        Action::Invalid => return Err(StoreError::Malformed("invalid binding id".into())),
        _ => return Err(unavailable()),
    };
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
    let refusal: Refusal = serde_json::from_slice(&bytes).ok()?;
    let code = if refusal.binding_id.is_none() && refusal.access_token.is_none() {
        Some(refusal.error.as_str())
    } else {
        None
    };
    let answer = fetch_answer(status, code, false, None);
    let consent_url = refusal.consent_url.filter(|link| consent_link(link));
    if answer == FetchAnswer::ConsentNeeded && consent_url.is_none() {
        return None;
    }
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
struct Refusal {
    error: String,
    consent_url: Option<String>,
    binding_id: Option<serde::de::IgnoredAny>,
    access_token: Option<serde::de::IgnoredAny>,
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

// formal: blocked — Decode the binding ID first, then the token only for a usable ID, then sample expiry only for a complete token. | JSON and system clock | Decided by access_publication::publication. | auth::person_access::fetch::tests::binding_decodes_stop_before_the_next_effect
fn decode_binding(
    bytes: &[u8],
    key: SecretValue,
    mark: String,
) -> Option<(Reply, Option<AccessHandle>)> {
    let Binding { binding_id } = serde_json::from_slice(bytes).ok()?;
    if !matches!(
        publication(Observation::Binding {
            id: binding_id.as_bytes(),
            purpose: Purpose::Inspect,
        }),
        Action::CheckToken
    ) {
        return None;
    }
    let issued = serde_json::from_slice::<Issued>(bytes).ok();
    let scopes: Vec<_> = issued
        .iter()
        .flat_map(|body| body.scope.split(' '))
        .collect();
    let services: Vec<_> = issued
        .iter()
        .flat_map(|body| &body.services)
        .map(|s| s.trim())
        .collect();
    let facts = issued.as_ref().map(|body| TokenFacts {
        error: body.error,
        refresh: body.refresh_token.is_some(),
        token_type: body.token_type.as_bytes(),
        lifetime: body.expires_in,
        token: body.access_token.as_bytes(),
        scopes: &scopes,
        services: &services,
        limited: body.limited,
        expiry: None,
    });
    let handle = AccessHandle {
        binding_id: SecretValue::new(binding_id),
        signing_key: key,
    };
    let decide = |facts| {
        publication(Observation::Binding {
            id: handle.binding_id.expose().as_bytes(),
            purpose: Purpose::Created(facts),
        })
    };
    let mut token = match (decide(facts), facts) {
        (Action::Reconcile, _) => return Some((Reply::empty(FetchAnswer::Unclear), Some(handle))),
        (Action::CheckExpiry, Some(token)) => token,
        _ => return None,
    };
    let expiry = SystemTime::now().checked_add(Duration::from_secs(token.lifetime));
    token.expiry = Some(expiry.is_some());
    let (Action::Accept, Some(expires_at)) = (decide(Some(token)), expiry) else {
        return None;
    };
    let issued = issued?;
    let mut reply = Reply::empty(FetchAnswer::Fetched);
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
    // formal: blocked — Read before attempting a return and retry only a local failure. | async, subject store and HTTP | Decided by access_publication::publication. | auth::person_access::tests::publication_tests::a_return_waits_for_the_owner_read_even_after_a_definite_refusal
    pub async fn return_access_for_erasure(
        &self,
        deletion: &layer2_core::account_deletion::AccountDeletion,
    ) -> Result<(), StoreError> {
        let read = self.store.erasure_binding(deletion).await;
        let status = match &read {
            Ok(Some(_)) => Return::Found,
            Ok(None) => Return::Missing,
            Err(StoreError::Malformed(_)) => Return::Malformed,
            Err(_) => Return::Unavailable,
        };
        let (choice, result) = match (publication(Observation::Return(status)), read) {
            (Action::Delete, Ok(Some(handle))) => {
                let sent = give_back(self, &handle).await;
                let status = match &sent {
                    Ok(()) => Return::Attempted,
                    Err(StoreError::Malformed(_)) => Return::Malformed,
                    Err(_) => Return::Unavailable,
                };
                (publication(Observation::Return(status)), sent)
            }
            (choice, result) => (choice, result.map(|_| ())),
        };
        match choice {
            Action::Warn => {
                tracing::warn!("Erasing undecodable subject access without a provider return");
                Ok(())
            }
            Action::Done => Ok(()),
            _ => Err(result.err().unwrap_or_else(|| {
                StoreError::Unavailable("cannot prepare binding return".into())
            })),
        }
    }
}

#[cfg(test)]
#[path = "binding_decode_tests.rs"]
mod tests;
