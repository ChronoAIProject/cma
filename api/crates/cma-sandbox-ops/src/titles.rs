//! Strict Responses adapter for automatic agent titles through one sandbox proxy.

use layer2_core::sandbox::PreparedAgentTitle;
use sha2::{Digest, Sha256};
use std::fmt;
use std::time::Duration;

use crate::rules::{body_fits, contains_bytes, model_endpoint_valid, title_failure_permanent};
mod prepared;

use super::model_request_budget::RequestBudgetContext;
use async_trait::async_trait;
use futures_util::StreamExt as _;
use layer2_core::sandbox::{
    AgentTitleGenerationError, AgentTitleGenerationRequest, AgentTitleGenerationResponse,
    AgentTitleGenerator, AGENT_TITLE_CALL_TIMEOUT_SECONDS,
};
use layer3_adapter::provider::ProviderEndpoint;
use reqwest::header::{
    HeaderMap, HeaderValue, ACCEPT, ACCEPT_ENCODING, AUTHORIZATION, CONTENT_ENCODING, CONTENT_TYPE,
};
use reqwest::{StatusCode, Url};
use serde::Serialize;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_REQUEST_BYTES: usize = 16 * 1024;
const MAX_RESPONSE_BYTES: usize = 16 * 1024;
const MAX_OUTPUT_TOKENS: u32 = 1024;

/// One HTTP client bound to the model-proxy endpoint of a single sandbox.
#[derive(Clone)]
pub struct HttpAgentTitleGenerator {
    endpoint: Url,
    deployment_model: String,
    client: reqwest::Client,
    maximum_response_body: usize,
    proxy_authorization: Option<HeaderValue>,
    request_budget: Option<RequestBudgetContext>,
}

impl fmt::Debug for HttpAgentTitleGenerator {
    // formal: blocked — std::fmt debug builder emits three fixed fields and omits authorization and budget | title_debug_reports_only_nonsensitive_configuration
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("HttpAgentTitleGenerator")
            .field("endpoint", &self.endpoint)
            .field("deployment_model", &self.deployment_model)
            .field("maximum_response_body", &self.maximum_response_body)
            .finish_non_exhaustive()
    }
}

impl HttpAgentTitleGenerator {
    /// Bind generation to the proxy URL resolved for the agent's durable sandbox.
    // formal: blocked — reqwest Url and timeout configuration; path suffix proved | responses_path_rule
    pub fn new(sandbox_proxy: &ProviderEndpoint, deployment_model: &str) -> Option<Self> {
        let sandbox_proxy_base_url = provider_endpoint_url(&sandbox_proxy.endpoint)?;
        Self::build(
            sandbox_proxy_base_url.as_str(),
            deployment_model,
            Duration::from_secs(AGENT_TITLE_CALL_TIMEOUT_SECONDS),
            MAX_RESPONSE_BYTES,
        )
    }

    // formal: blocked — reqwest Url/client construction uses title_client_settings with the trimmed model and supplied timeout and bound | title_client_settings_rule
    fn build(
        sandbox_proxy_base_url: &str,
        deployment_model: &str,
        request_timeout: Duration,
        maximum_response_body: usize,
    ) -> Option<Self> {
        let endpoint = title_endpoint(sandbox_proxy_base_url)?;
        let deployment_model = crate::review_rules::title_client_settings(
            deployment_model.trim(),
            request_timeout.as_nanos(),
            maximum_response_body,
        )?
        .to_owned();
        let client = cma_kit_http::outgoing::no_redirect_client()
            .retry(reqwest::retry::never())
            .connect_timeout(CONNECT_TIMEOUT.min(request_timeout))
            .timeout(request_timeout)
            .build()
            .ok()?;
        Some(Self {
            endpoint,
            deployment_model,
            client,
            maximum_response_body,
            proxy_authorization: None,
            request_budget: None,
        })
    }

    // formal: blocked — reqwest HeaderValue parsing and sensitivity flag | responses_path_rule
    pub fn with_proxy_authorization(mut self, value: &str) -> Option<Self> {
        let mut value = HeaderValue::from_str(nonempty(value)?).ok()?;
        value.set_sensitive(true);
        self.proxy_authorization = Some(value);
        Some(self)
    }

    // formal: no decision — Retain supplied budget context
    pub fn with_request_budget(mut self, context: RequestBudgetContext) -> Self {
        self.request_budget = Some(context);
        self
    }

    #[cfg(test)]
    fn fixture(
        sandbox_proxy_base_url: &str,
        deployment_model: &str,
        timeout: Duration,
        maximum_response_body: usize,
    ) -> Self {
        Self::build(
            sandbox_proxy_base_url,
            deployment_model,
            timeout,
            maximum_response_body,
        )
        .expect("the title-generator fixture configuration is valid")
    }

    // formal: blocked — Serde JSON, reqwest construction and async budget reservation follow title_request_model and model_body | title_request_model_rule
    async fn prepare_request(
        &self,
        request: AgentTitleGenerationRequest,
    ) -> Result<Box<dyn PreparedAgentTitle>, AgentTitleGenerationError> {
        let deadline =
            tokio::time::Instant::now() + Duration::from_secs(AGENT_TITLE_CALL_TIMEOUT_SECONDS);
        if !crate::review_rules::title_request_model(request.model().trim(), &self.deployment_model) {
            return Err(AgentTitleGenerationError::unavailable());
        }
        let body = serde_json::to_vec(&ResponsesRequest {
            model: &self.deployment_model,
            instructions: request.system_prompt(),
            input: [
                ResponsesInput {
                    role: "user",
                    content: request.owner_message(),
                },
                ResponsesInput {
                    role: "assistant",
                    content: request.assistant_message(),
                },
            ],
            stream: false,
            store: false,
            max_output_tokens: MAX_OUTPUT_TOKENS,
            reasoning: TitleReasoning { effort: "low" },
        })
        .map_err(|_| AgentTitleGenerationError::unavailable())?;
        if !crate::review_rules::model_body(body.len(), MAX_REQUEST_BYTES, false) {
            return Err(AgentTitleGenerationError::unavailable());
        }

        let mut authorization = HeaderValue::from_str(&format!("Bearer {}", request.bearer()))
            .map_err(|_| AgentTitleGenerationError::unavailable())?;
        authorization.set_sensitive(true);
        let mut headers = HeaderMap::new();
        headers.insert(AUTHORIZATION, authorization);
        if let Some(value) = &self.proxy_authorization {
            headers.insert("open-sandbox-api-key", value.clone());
        }
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
        headers.insert(ACCEPT_ENCODING, HeaderValue::from_static("identity"));

        let permit = match &self.request_budget {
            Some(budget) => budget
                .reserve(&body)
                .await
                .map_err(AgentTitleGenerationError::budget)?,
            None => None,
        };

        let request_digest = format!("{:x}", Sha256::digest(&body));
        let frozen = self
            .client
            .post(self.endpoint.clone())
            .headers(headers)
            .body(body)
            .build()
            .map_err(|_| AgentTitleGenerationError::unavailable())?;
        Ok(Box::new(prepared::Prepared {
            generator: self.clone(),
            request,
            frozen,
            permit,
            deadline,
            request_digest,
        }))
    }

    // formal: blocked — reqwest response streaming, HTTP header and Serde projections; bounded body, protected text and refusal status use proved rules; response parser remains open | public_model_endpoint_refusals
    async fn receive(
        &self,
        request: &AgentTitleGenerationRequest,
        response: reqwest::Response,
        permit: Option<super::model_request_budget::RequestPermit>,
    ) -> Result<AgentTitleGenerationResponse, AgentTitleGenerationError> {
        if response.status() != StatusCode::OK {
            let status = response.status();
            let mut body = Vec::new();
            let mut stream = response.bytes_stream();
            while let Some(Ok(chunk)) = stream.next().await {
                if !body_fits(body.len(), chunk.len(), self.maximum_response_body) {
                    break;
                }
                body.extend_from_slice(&chunk);
            }
            let failure = generation_failure(status, &body);
            // Status only: the body may echo request content (#2266).
            tracing::warn!(target: "cma::sandbox::titles",
                status = status.as_u16(),
                permanent = failure.is_permanent(),
                "agent title provider request refused"
            );
            return Err(failure);
        }
        if !crate::review_rules::title_response_headers(
            response.headers().get_all(CONTENT_TYPE).iter().count(),
            response
                .headers()
                .get(CONTENT_TYPE)
                .is_some_and(is_utf8_json),
            response.headers().contains_key(CONTENT_ENCODING),
            headers_contain(response.headers(), request.bearer().as_bytes())
                || self
                    .proxy_authorization
                    .as_ref()
                    .is_some_and(|value| headers_contain(response.headers(), value.as_bytes())),
        ) {
            return Err(AgentTitleGenerationError::unavailable());
        }

        let mut body = Vec::new();
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|_| AgentTitleGenerationError::unavailable())?;
            if !body_fits(body.len(), chunk.len(), self.maximum_response_body) {
                return Err(AgentTitleGenerationError::unavailable());
            }
            body.extend_from_slice(&chunk);
        }
        if !crate::review_rules::model_body(
            body.len(),
            self.maximum_response_body,
            contains_bytes(&body, request.bearer().as_bytes())
                || self
                    .proxy_authorization
                    .as_ref()
                    .is_some_and(|value| contains_bytes(&body, value.as_bytes())),
        ) {
            return Err(AgentTitleGenerationError::unavailable());
        }
        if let Some(permit) = permit {
            permit
                .settle(&body)
                .await
                .map_err(AgentTitleGenerationError::budget)?;
        }
        let title = response_title(&body).ok_or_else(AgentTitleGenerationError::unavailable)?;
        if contains_bytes(title.as_bytes(), request.bearer().as_bytes())
            || self
                .proxy_authorization
                .as_ref()
                .is_some_and(|value| contains_bytes(title.as_bytes(), value.as_bytes()))
        {
            return Err(AgentTitleGenerationError::unavailable());
        }
        Ok(AgentTitleGenerationResponse::new(title))
    }
}

#[async_trait]
impl AgentTitleGenerator for HttpAgentTitleGenerator {
    // formal: blocked — Async trait dispatch forwards the original title request to HTTP preparation | public_budget_settlement_preserves_counts_and_error_order
    async fn prepare(
        &self,
        request: AgentTitleGenerationRequest,
    ) -> Result<Box<dyn PreparedAgentTitle>, AgentTitleGenerationError> {
        self.prepare_request(request).await
    }

    // formal: blocked — Async trait dispatch prepares then sends the original title request and retains the budget result | public_budget_settlement_preserves_counts_and_error_order
    async fn generate(
        &self,
        request: AgentTitleGenerationRequest,
    ) -> Result<AgentTitleGenerationResponse, AgentTitleGenerationError> {
        self.prepare_request(request).await?.dispatch().await
    }
}

#[derive(Serialize)]
struct ResponsesRequest<'a> {
    model: &'a str,
    instructions: &'static str,
    input: [ResponsesInput<'a>; 2],
    stream: bool,
    store: bool,
    max_output_tokens: u32,
    reasoning: TitleReasoning,
}

#[derive(Serialize)]
struct TitleReasoning {
    effort: &'static str,
}

#[derive(Serialize)]
struct ResponsesInput<'a> {
    role: &'static str,
    content: &'a str,
}

// formal: core — Trim and parse library URL around the proved absolute-path and scheme qualification | review_rules::endpoint_scheme
fn provider_endpoint_url(value: &str) -> Option<Url> {
    let value = value.trim().trim_end_matches('/');
    use crate::review_rules::{endpoint_scheme, EndpointScheme};
    let candidate =
        match endpoint_scheme(value.as_bytes(), contains_bytes(value.as_bytes(), b"://")) {
            EndpointScheme::Refuse => return None,
            EndpointScheme::Keep => value.to_owned(),
            EndpointScheme::AddHttps => format!("https://{value}"),
        };
    let endpoint = Url::parse(&candidate).ok()?;
    title_endpoint(endpoint.as_str()).map(|_| endpoint)
}

// formal: core — Reqwest URL parsing and construction use proved endpoint qualification and path suffix | rules::model_endpoint_valid
fn title_endpoint(base_url: &str) -> Option<Url> {
    let base = Url::parse(base_url.trim_end_matches('/')).ok()?;
    if !model_endpoint_valid(
        base.scheme(),
        base.host_str().is_some(),
        base.username().is_empty(),
        base.password().is_some(),
        base.query().is_some(),
        base.fragment().is_some(),
    ) {
        return None;
    }
    let suffix = responses_path_suffix(base.path().trim_end_matches('/'));
    Url::parse(&format!("{}{suffix}", base.as_str().trim_end_matches('/'))).ok()
}

pub(crate) use crate::rules::responses_path_suffix;

// formal: blocked — Unicode string trim and emptiness projection | responses_path_rule
fn nonempty(value: &str) -> Option<&str> {
    let value = value.trim();
    (!value.is_empty()).then_some(value)
}

// formal: core — HeaderValue conversion and parameter splitting apply the exact ASCII-folded media type and charset decisions | review_rules::json_media
fn is_utf8_json(value: &HeaderValue) -> bool {
    let Ok(value) = value.to_str() else {
        return false;
    };
    use crate::review_rules::{ascii_case_equal, json_media, ContentType};
    let (media_type, parameter) = match value.split_once(';') {
        None => (value, ContentType::NoParameter),
        Some((media_type, parameter)) => {
            let is_utf8 = parameter
                .trim_ascii()
                .split_once('=')
                .is_some_and(|(name, charset)| {
                    ascii_case_equal(name.as_bytes(), b"charset")
                        && (ascii_case_equal(charset.as_bytes(), b"utf-8")
                            || ascii_case_equal(charset.as_bytes(), b"\"utf-8\""))
                });
            (
                media_type,
                if is_utf8 {
                    ContentType::CharsetUtf8
                } else {
                    ContentType::OtherParameter
                },
            )
        }
    };
    json_media(
        ascii_case_equal(media_type.trim_ascii().as_bytes(), b"application/json"),
        parameter,
    )
}

// formal: blocked — Serde JSON decoding projects direct text and every ordered content entry for title_response_text | title_response_text_rule
fn response_title(body: &[u8]) -> Option<String> {
    use crate::review_rules::{title_response_text, TitleOutputPiece, TitleTextSelection};

    let response: serde_json::Value = serde_json::from_slice(body).ok()?;
    let direct = response.get("output_text").and_then(|value| value.as_str());
    let pieces = response
        .get("output")
        .and_then(|value| value.as_array())
        .into_iter()
        .flatten()
        .flat_map(|item| {
            item.get("content")
                .and_then(|value| value.as_array())
                .into_iter()
                .flatten()
                .map(move |content| TitleOutputPiece {
                    parent: item.get("type").and_then(|value| value.as_str()),
                    kind: content.get("type").and_then(|value| value.as_str()),
                    text: content.get("text").and_then(|value| value.as_str()),
                })
        })
        .collect::<Vec<_>>();
    match title_response_text(direct, &pieces) {
        TitleTextSelection::Direct(text) => Some(text.to_owned()),
        TitleTextSelection::Piece(index) => pieces[index].text.map(str::to_owned),
        TitleTextSelection::Missing => None,
    }
}

// formal: core — reqwest header iterator and byte projections use the proved contiguous byte comparison | rules::contains_bytes
fn headers_contain(headers: &HeaderMap, protected: &[u8]) -> bool {
    for (name, value) in headers.iter() {
        if contains_bytes(name.as_str().as_bytes(), protected)
            || contains_bytes(value.as_bytes(), protected)
        {
            return true;
        }
    }
    false
}

#[cfg(test)]
#[path = "titles_tests.rs"]
mod tests;

// formal: core — Serde projection uses exact proved quota code membership and reqwest status refusal classification | rules::title_failure_permanent
fn generation_failure(status: StatusCode, body: &[u8]) -> AgentTitleGenerationError {
    let denied_quota = serde_json::from_slice::<serde_json::Value>(body)
        .ok()
        .is_some_and(|body| {
            ["code", "type"].iter().any(|key| {
                body.get("error")
                    .and_then(|error| error.get(key))
                    .and_then(|value| value.as_str())
                    .is_some_and(crate::review_rules::permanent_quota_code)
            })
        });
    if title_failure_permanent(status.as_u16(), denied_quota) {
        AgentTitleGenerationError::permanent()
    } else {
        AgentTitleGenerationError::unavailable()
    }
}
