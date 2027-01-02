//! Acquire one personal binding and its first short token from the issuer.
use std::time::{Duration, SystemTime};

use layer2_core::{StoreError, SubjectId};
use reqwest::{header, Method, Response, Url};
use serde::Deserialize;
use tokio::time::timeout;
use zeroize::Zeroizing;

use super::{proof, publish::Fetched};
use crate::{
    access_gap::BindingOffer,
    access_offer::{offer_step, Endpoint, OfferEvent, OfferStep},
    access_publication::{
        publication, Action, Binding as Purpose, Issued as TokenFacts, Observation, Return,
    },
    auth::{AuthMode, AuthState},
    person_access::FetchAnswer,
    provider::identity_throttle::RetryAfter,
    AccessHandle, DurableSubjectTokens, SecretValue,
};

const LIMIT: usize = 16 * 1024;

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
    // formal: blocked — Read the last refusal before asking the issuer. | async, HTTP | Decided by access_offer::offer_step. | auth::person_access::tests::offer_tests::the_empty_question_retains_only_definite_application_answers
    pub async fn probe_key_access(&self) -> BindingOffer {
        self.probe(self.access_offer.off()).await
    }

    // formal: blocked — Ask the issuer at the start of each round and then apply the answer. | async, HTTP | Decided by access_offer::offer_step. | auth::person_access::tests::availability_tests::one_server_probes_immediately_then_once_per_round_even_after_a_fault
    pub(super) async fn refresh_access_offer(&self) -> BindingOffer {
        self.probe(false).await
    }

    // formal: no decision — Pair the parsed transport address with the same provider credentials.
    fn binding_endpoint(&self) -> Option<(Url, &str, &str)> {
        let AuthMode::Provider {
            base_url,
            client_id,
            client_secret,
            ..
        } = &self.mode
        else {
            return None;
        };
        Some((endpoint(base_url)?, client_id, client_secret))
    }

    // formal: blocked — Send the empty question, read the selected reply and record a definite answer. | async, HTTP | Decided by access_offer::offer_step. | auth::person_access::tests::offer_tests::the_empty_question_retains_only_definite_application_answers
    async fn probe(&self, off: bool) -> BindingOffer {
        let target = self.binding_endpoint();
        let action = offer_step(OfferEvent::Probe {
            off,
            configured: target.is_some(),
        });
        let (budget, url, client_id, client_secret) = match (action, target) {
            (OfferStep::ProbeResult(answer, _), _) => return answer,
            (OfferStep::SendSeconds(budget), Some((url, id, secret))) => (budget, url, id, secret),
            _ => return BindingOffer::Fault,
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
            let code = match offer_step(OfferEvent::Status(Endpoint::Probe, status)) {
                OfferStep::ReadProbe => bounded(response).await.ok()?.and_then(|bytes| {
                    serde_json::from_slice::<ProbeError>(&bytes)
                        .ok()
                        .map(|v| v.error)
                }),
                _ => None,
            };
            Some((status, code))
        };
        let reply = timeout(Duration::from_secs(budget), ask)
            .await
            .ok()
            .flatten();
        let status = reply.as_ref().map(|(status, _)| *status);
        let code = reply.as_ref().and_then(|(_, code)| code.as_deref());
        let OfferStep::ProbeResult(answer, update) = offer_step(OfferEvent::Probed(status, code))
        else {
            return BindingOffer::Fault;
        };
        if let Some(state) = update {
            self.access_offer.record(state);
        }
        answer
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

// formal: blocked — Check the offer before sending and return any unused binding before replying. | async, HTTP | Decided by access_offer::offer_step. | auth::person_access::tests::offer_tests::an_unused_binding_is_returned_before_the_reply_without_replacing_a_concurrent_refusal
pub(super) async fn ask(
    auth: &AuthState,
    subject: &SubjectId,
    evidence: Evidence<'_>,
    mark: String,
) -> Reply {
    let budget = match offer_step(OfferEvent::Bind {
        off: auth.access_offer.off(),
    }) {
        OfferStep::StatusOnly(answer) => return Reply::empty(answer),
        OfferStep::SendSeconds(seconds) => Duration::from_secs(seconds),
        _ => return Reply::empty(FetchAnswer::Unclear),
    };
    let result = timeout(budget, request(auth, evidence, mark))
        .await
        .ok()
        .flatten();
    let step = offer_step(OfferEvent::Finished {
        answer: result.as_ref().map(|(reply, _)| reply.answer),
        unused: result.as_ref().is_some_and(|(_, handle)| handle.is_some()),
    });
    match (step, result) {
        (OfferStep::ReturnUnused, Some((reply, Some(handle)))) => {
            let _ = auth.return_if_displaced(subject, &handle, None).await;
            reply
        }
        (OfferStep::Record(state), Some((reply, _))) => {
            auth.access_offer.record(state);
            reply
        }
        (OfferStep::Skip, Some((reply, _))) => reply,
        _ => Reply::empty(FetchAnswer::Unclear),
    }
}

// formal: blocked — Sign and send the binding request before reading the reply selected by status. | async, HTTP | Decided by access_offer::offer_step and access_offer::refusal_answer. | auth::person_access::tests::only_explicit_provider_wide_refusals_suppress_the_next_exchange
async fn request(
    auth: &AuthState,
    evidence: Evidence<'_>,
    mark: String,
) -> Option<(Reply, Option<AccessHandle>)> {
    let target = auth.binding_endpoint();
    let signed = target.as_ref().and_then(|(url, _, _)| {
        let key = proof::generate_key().ok()?;
        let signature = proof::sign(&key, &Method::POST, url).ok()?;
        Some((key, signature))
    });
    let action = offer_step(OfferEvent::Prepare {
        configured: target.is_some(),
        signed: signed.is_some(),
        identity: matches!(evidence, Evidence::Identity(_)),
    });
    let subject_token_type = match action {
        OfferStep::Identity => "urn:nyxid:params:oauth:token-type:identity-assertion",
        OfferStep::Bearer => "urn:ietf:params:oauth:token-type:access_token",
        _ => return None,
    };
    let (url, client_id, client_secret) = target?;
    let (key, signature) = signed?;
    let (Evidence::Identity(subject_token) | Evidence::Bearer(subject_token)) = evidence;
    let response = auth.http.post(auth.transport_url(url.as_str()))
        .basic_auth(client_id, Some(client_secret))
        .header("DPoP", signature)
        .json(&serde_json::json!({"subject_token_type":subject_token_type,"subject_token":subject_token}))
        .send().await.ok()?;
    let status = response.status().as_u16();
    let retry_after = RetryAfter::from_headers(response.headers()).seconds();
    let action = offer_step(OfferEvent::Status(Endpoint::Binding, status));
    if let OfferStep::StatusOnly(answer) = action {
        return Some((
            Reply {
                retry_after: Some(retry_after),
                ..Reply::empty(answer)
            },
            None,
        ));
    }
    let bytes = bounded(response).await.ok()??;
    if action == OfferStep::ReadBinding {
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
}

// Repeated issuance fields contradict an application refusal without invalidating other replies.
#[derive(Deserialize)]
struct Issuance {
    refresh_token: Option<serde::de::IgnoredAny>,
    token_type: Option<serde::de::IgnoredAny>,
    issued_token_type: Option<serde::de::IgnoredAny>,
    expires_in: Option<serde::de::IgnoredAny>,
}

// formal: blocked — Stop if serde_json::from_slice::<Refusal> fails, then decode Issuance separately. | serde_json | Pass the second decoder's success and each non-null field to access_offer::refusal_answer. | auth::person_access::tests::offer_tests::repeated_issuance_fields_preserve_the_consent_question_and_link
pub(in crate::auth) fn read_refusal(status: u16, bytes: &[u8], link: bool) -> Option<FetchAnswer> {
    let body: Refusal = serde_json::from_slice(bytes).ok()?;
    let issuance = serde_json::from_slice::<Issuance>(bytes).ok();
    crate::access_offer::refusal_answer(
        status,
        &body.error,
        crate::access_offer::IssuanceFields {
            binding_id: body.binding_id.is_some(),
            access_token: body.access_token.is_some(),
            readable: issuance.is_some(),
            refresh_token: issuance.as_ref().is_some_and(|v| v.refresh_token.is_some()),
            token_type: issuance.as_ref().is_some_and(|v| v.token_type.is_some()),
            issued_token_type: issuance
                .as_ref()
                .is_some_and(|v| v.issued_token_type.is_some()),
            expires_in: issuance.as_ref().is_some_and(|v| v.expires_in.is_some()),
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

// formal: blocked — Check the headers before reading and each chunk before buffering it. | async, HTTP | Decided by access_offer::offer_step. | auth::person_access::fetch::tests::a_refused_header_or_chunk_stops_before_the_next_read
async fn bounded(mut response: Response) -> Result<Option<Zeroizing<Vec<u8>>>, reqwest::Error> {
    let headers = response.headers();
    let length = response.content_length();
    let range = headers.contains_key(header::CONTENT_RANGE);
    let link = headers.contains_key(header::LINK);
    let multipart = headers.get(header::CONTENT_TYPE).is_some_and(|v| {
        v.to_str()
            .ok()
            .is_none_or(|s| s.trim().to_ascii_lowercase().starts_with("multipart/"))
    });
    let fits = |buffered, incoming| {
        offer_step(OfferEvent::Buffer {
            renewal: false,
            length,
            range,
            link,
            multipart,
            buffered,
            incoming,
        }) == OfferStep::Permit
    };
    if !fits(0, 0) {
        return Ok(None);
    }
    let mut bytes = Zeroizing::new(Vec::with_capacity(LIMIT));
    while let Some(part) = response.chunk().await? {
        if !fits(bytes.len(), part.len()) {
            return Ok(None);
        }
        bytes.extend_from_slice(&part);
    }
    let first = bytes.trim_ascii_start().first().copied();
    Ok((offer_step(OfferEvent::Object(first)) == OfferStep::Permit).then_some(bytes))
}

// formal: blocked — Reject an unparseable provider link before checking the parsed destination. | reqwest::Url | consent_guidance::consent_destination checks the original text and the parsed URL parts on either side of parsing. | access_consent::io::consent_reads_follow_owner_and_provider_decisions
pub(super) fn consent_link(link: &str) -> bool {
    use crate::consent_guidance::{LinkAction, LinkRequest};
    let Some(url) = super::services::parse_destination(link) else {
        return false;
    };
    super::services::destination(&url, LinkRequest::Provider) == LinkAction::Use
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
#[path = "fetch_tests.rs"]
mod tests;
