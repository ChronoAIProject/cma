//! Direct, bounded submission of an already frozen request. No detached start,
//! input reconstruction or automatic retry is allowed at this boundary.
use super::{client::acquire, parse_sse, ProviderClient, ProviderError, RecoveryIdentity};
use cmaeg_core::{
    channel::Secret,
    ids::{IdempotencyKey, ProviderSlug},
};
#[path = "frozen_refusal.rs"]
pub(super) mod refusal;
use crate::telemetry::provider_failure::{self, ProviderCall};
use futures_util::StreamExt;
use serde_json::Value;
use std::{collections::BTreeMap, time::Duration};

pub(crate) enum FrozenSubmission {
    Accepted(String),
    NotAccepted,
    NotAcceptedWithCode {
        code: String,
        retry_after: Option<Duration>,
    },
    Rejected(String),
    Unknown,
}
pub(crate) struct FrozenSubmissionTelemetry<'a> {
    pub nyxid_trace: bool,
    pub timing: Option<crate::telemetry::timing::IngressTiming>,
    pub on_submit: Option<Box<dyn FnOnce() + Send + 'a>>,
}

impl ProviderClient {
    pub(crate) async fn submit_frozen(
        &self,
        provider: &ProviderSlug,
        bytes: Vec<u8>,
        idempotency: &IdempotencyKey,
        metadata: &BTreeMap<String, String>,
        credential: &Secret,
        telemetry: FrozenSubmissionTelemetry<'_>,
    ) -> FrozenSubmission {
        let FrozenSubmissionTelemetry {
            nyxid_trace,
            timing,
            on_submit,
        } = telemetry;
        if let Err(error) = self.record_worker_key(credential).await {
            failed(provider, &error);
            return FrozenSubmission::NotAccepted;
        }
        let handle = match self.handle(provider) {
            Ok(handle) => handle,
            Err(error) => {
                failed(provider, &error);
                return FrozenSubmission::Rejected("provider_not_configured".into());
            }
        };
        if handle.entry.paths.recovery.is_none() {
            failed(
                provider,
                &ProviderError::InvalidRequest("provider_recovery_required".into()),
            );
            return FrozenSubmission::Rejected("provider_recovery_required".into());
        }
        if bytes.len() > 1024 * 1024 {
            failed(
                provider,
                &ProviderError::InvalidRequest("provider_body_too_large".into()),
            );
            return FrozenSubmission::Rejected("provider_body_too_large".into());
        }
        let Ok(url) = handle.entry.url("responses", &[]) else {
            failed(
                provider,
                &ProviderError::InvalidRequest("provider_path_invalid".into()),
            );
            return FrozenSubmission::Rejected("provider_path_invalid".into());
        };
        let _permit = match acquire(&handle.inflight).await {
            Ok(permit) => permit,
            Err(error) => {
                failed(provider, &error);
                return FrozenSubmission::NotAccepted;
            }
        };
        // Any timeout after entering the transport is uncertain, even if no
        // response headers arrived. Cancellation drops this awaited future.
        let deadline = self.request_timeout.min(Duration::from_secs(20));
        tokio::time::timeout(deadline, async {
            let mut trace = crate::telemetry::turn_trace::ProviderReader::new(
                self.turn_trace_enabled,
                provider.as_str() == "nyxbot" && nyxid_trace,
                None,
            );
            if let Some(trace) = &mut trace {
                trace.begin_source();
            }
            if let Some(on_submit) = on_submit {
                on_submit();
            }
            let observed = match handle
                .responses
                .send_with_trace(
                    url,
                    credential.as_str(),
                    idempotency.as_str(),
                    bytes,
                    timing,
                    self.turn_trace_enabled && provider.as_str() == "nyxbot" && nyxid_trace,
                )
                .await
            {
                Ok(response) => response,
                Err(error) => {
                    failed(provider, &error);
                    return FrozenSubmission::Unknown;
                }
            };
            if let Some(trace) = &mut trace {
                trace.response(
                    observed.response.headers(),
                    observed.response.status().as_u16(),
                );
            }
            validate_response(
                provider,
                observed.response,
                metadata,
                observed.written_at,
                trace.as_deref_mut(),
                self.funding_checkout.as_ref(),
            )
            .await
        })
        .await
        .unwrap_or_else(|_| {
            provider_failure::start_timeout(provider.as_str());
            FrozenSubmission::Unknown
        })
    }
}

fn failed(provider: &ProviderSlug, error: &ProviderError) {
    provider_failure::start_failed(provider.as_str(), ProviderCall::Responses, error);
}

async fn validate_response(
    provider: &ProviderSlug,
    response: reqwest::Response,
    metadata: &BTreeMap<String, String>,
    written_at: std::time::Instant,
    trace: Option<&mut crate::telemetry::turn_trace::ProviderReader>,
    funding_checkout: Option<&refusal::CheckoutPolicy>,
) -> FrozenSubmission {
    if response.status() != reqwest::StatusCode::OK {
        let (verdict, diagnostic) = refusal::refusal(response, funding_checkout).await;
        failed(provider, &diagnostic);
        return verdict;
    }
    let Some(response_id) = response
        .headers()
        .get("x-cma-response-id")
        .and_then(|header| header.to_str().ok())
        .map(str::to_owned)
    else {
        failed(
            provider,
            &ProviderError::ResponseMalformed("invalid acceptance".into()),
        );
        return FrozenSubmission::Unknown;
    };
    if response
        .headers()
        .get_all("x-cma-response-id")
        .iter()
        .count()
        != 1
        || response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split(';').next())
            .map(str::trim)
            != Some("text/event-stream")
    {
        failed(
            provider,
            &ProviderError::ResponseMalformed("invalid acceptance".into()),
        );
        return FrozenSubmission::Unknown;
    }
    let identity = RecoveryIdentity {
        response_id: response_id.clone(),
        native_agent_id: None,
        metadata: metadata.clone(),
    };
    let mut total = 0usize;
    let wire = response.bytes_stream().map(move |chunk| {
        let chunk = chunk.map_err(|_| "transport")?;
        total = total.saturating_add(chunk.len());
        if total > 1024 * 1024 {
            return Err("acceptance prefix exceeds byte limit");
        }
        Ok(chunk)
    });
    let mut frames = Box::pin(parse_sse(wire));
    let Some(Ok(frame)) = frames.next().await else {
        failed(
            provider,
            &ProviderError::Sse("invalid acceptance stream".into()),
        );
        return FrozenSubmission::Unknown;
    };
    let Ok(value) = serde_json::from_str::<Value>(&frame.data) else {
        failed(
            provider,
            &ProviderError::ResponseMalformed("invalid acceptance".into()),
        );
        return FrozenSubmission::Unknown;
    };
    if frame.id.as_deref() != Some("0")
        || frame
            .event
            .as_deref()
            .is_some_and(|event| event != "response.created")
        || value["type"] != "response.created"
        || value["sequence_number"].as_u64() != Some(0)
        || value["response"]["status"] != "queued"
        || identity.snapshot(value["response"].clone()).is_err()
    {
        failed(
            provider,
            &ProviderError::ResponseMalformed("invalid acceptance".into()),
        );
        return FrozenSubmission::Unknown;
    }
    if let Some(trace) = trace {
        trace.event(&value);
    }
    provider_failure::accepted(provider.as_str(), written_at, std::time::Instant::now());
    FrozenSubmission::Accepted(response_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn preflight_rejection_does_not_mark_a_provider_submission() {
        let registry = super::super::ProviderRegistry::parse(
            r#"[{"slug":"cma_codex","base_url":"http://127.0.0.1:1","kind":"responses_http","max_inflight":1,"paths":{"agent_card":"/card","binding":"/bindings/{binding_id}","conversation":"/bindings/{binding_id}/conversations/{conversation_id}","responses":"/responses"}}]"#,
        )
        .unwrap();
        let deadline = Duration::from_secs(1);
        let client = ProviderClient::new(registry, deadline, deadline, 1).unwrap();
        let result = client
            .submit_frozen(
                &ProviderSlug::new("cma_codex").unwrap(),
                Vec::new(),
                &IdempotencyKey::new("fixture-attempt").unwrap(),
                &BTreeMap::new(),
                &Secret::new("fixture-credential"),
                FrozenSubmissionTelemetry {
                    nyxid_trace: false,
                    timing: None,
                    on_submit: Some(Box::new(|| {
                        panic!("provider preflight prevented submission")
                    })),
                },
            )
            .await;
        assert!(
            matches!(result, FrozenSubmission::Rejected(code) if code == "provider_recovery_required")
        );
    }
}

#[cfg(test)]
#[path = "frozen_observability_tests.rs"]
mod observability_tests;
