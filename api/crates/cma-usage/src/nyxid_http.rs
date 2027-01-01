//! Raw usage HTTP transport with an application-supplied token provider.

use crate::{
    allocated_transport::TransportError,
    nyxid_response_rules::{
        nyxid_request_body, nyxid_response_body, nyxid_response_chunk, nyxid_response_start,
        nyxid_retry_after, NyxIdResponseBody, NyxIdResponseStart,
    },
};
use std::time::{Duration, SystemTime};

#[async_trait::async_trait]
pub trait UsageTokens: Send + Sync {
    type Token: Send + Sync;

    async fn token(&self) -> Result<Self::Token, TransportError>;
    async fn rejected(&self, token: &Self::Token) -> Result<Option<Self::Token>, TransportError>;
    fn bearer(token: &Self::Token) -> &str;
}

pub struct NyxIdUsageTransport<Tokens> {
    http: reqwest::Client,
    base: reqwest::Url,
    tokens: Tokens,
}

impl<Tokens: UsageTokens> NyxIdUsageTransport<Tokens> {
    // formal: blocked — Reqwest ClientBuilder uses the kit's proved no-follow redirect policy and the original connection and request timeouts. | retry_after_is_bounded_redirects_are_refused_and_response_bytes_are_limited
    pub fn with_tokens(base: reqwest::Url, tokens: Tokens) -> Result<Self, String> {
        let http = cma_kit_http::outgoing::no_redirect_client()
            .timeout(Duration::from_secs(5))
            .connect_timeout(Duration::from_secs(2))
            .retry(reqwest::retry::never())
            .user_agent("CMA-Sandbox-Usage/1")
            .build()
            .map_err(|_| "cannot construct usage transport".to_string())?;
        Ok(Self { http, base, tokens })
    }

    // formal: core — Check the real response status before polling its bounded body, and classify the actual decoded conflict code. | nyxid_response_rules::nyxid_response_start
    pub(super) async fn send(
        &self,
        method: reqwest::Method,
        path: &[&str],
        body: Option<&[u8]>,
        query: &[(&str, &str)],
    ) -> Result<Option<Vec<u8>>, TransportError> {
        let get = method == reqwest::Method::GET;
        let mut url = self.base.clone();
        url.path_segments_mut()
            .map_err(|_| TransportError::Invalid)?
            .pop_if_empty()
            .extend(path);
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query.iter().copied());
        }
        let mut request = self
            .http
            .request(method, url)
            .header(reqwest::header::ACCEPT, "application/json");
        if let Some(bytes) = body {
            if !nyxid_request_body(bytes.len()) {
                return Err(TransportError::Invalid);
            }
            request = request
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(bytes.to_vec());
        }
        let retry = request.try_clone().ok_or(TransportError::Invalid)?;
        let token = self.tokens.token().await?;
        let mut response = request
            .bearer_auth(Tokens::bearer(&token))
            .send()
            .await
            .map_err(|_| TransportError::Unavailable)?;
        if matches!(
            nyxid_response_start(response.status().as_u16(), get),
            NyxIdResponseStart::Unauthorized
        ) {
            if let Some(fresh) = self.tokens.rejected(&token).await? {
                drop(response);
                response = retry
                    .bearer_auth(Tokens::bearer(&fresh))
                    .send()
                    .await
                    .map_err(|_| TransportError::Unavailable)?;
            }
        }

        let status = response.status().as_u16();
        let read_conflict_code = match nyxid_response_start(status, get) {
            NyxIdResponseStart::Absent => return Ok(None),
            NyxIdResponseStart::Unauthorized => return Err(TransportError::Unauthorized),
            NyxIdResponseStart::Forbidden => return Err(TransportError::Forbidden),
            NyxIdResponseStart::RateLimited => {
                let raw = response.headers().get(reqwest::header::RETRY_AFTER).and_then(|v| v.to_str().ok());
                let delta = raw.and_then(|value| value.parse::<u64>().ok());
                let date = if delta.is_none() {
                    raw.and_then(|value| httpdate::parse_http_date(value).ok())
                        .map(|at| at.duration_since(SystemTime::now()).unwrap_or_default().as_secs())
                } else {
                    None
                };
                return Err(TransportError::RateLimited(nyxid_retry_after(delta, date)));
            }
            NyxIdResponseStart::Unavailable => return Err(TransportError::Unavailable),
            NyxIdResponseStart::ReadBody => false,
            NyxIdResponseStart::ReadConflictBody => true,
        };

        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| TransportError::Unavailable)? {
            if !nyxid_response_chunk(bytes.len(), chunk.len()) {
                return Err(TransportError::Invalid);
            }
            bytes.extend_from_slice(&chunk);
        }

        #[derive(serde::Deserialize)]
        struct ErrorCode {
            error: String,
        }
        let code = if read_conflict_code {
            serde_json::from_slice::<ErrorCode>(&bytes).ok()
        } else {
            None
        };
        let code = code.as_ref().map(|code| code.error.as_str());
        match nyxid_response_body(status, get, path, code) {
            NyxIdResponseBody::Accepted => Ok(Some(bytes)),
            NyxIdResponseBody::CursorChanged => Err(TransportError::CursorChanged),
            NyxIdResponseBody::Prerequisite => Err(TransportError::Prerequisite),
            NyxIdResponseBody::Conflict => Err(TransportError::Conflict),
            NyxIdResponseBody::Invalid => Err(TransportError::Invalid),
        }
    }

    #[cfg(feature = "test-support")]
    // formal: core — Test the real HTTP classification with a caller-supplied completeness fixture. | nyxid_response_rules::nyxid_response_body
    pub async fn submit_completeness_fixture(
        &self,
        payload: &[u8],
    ) -> Result<Option<Vec<u8>>, TransportError> {
        self.send(reqwest::Method::POST, &["usage-completeness"], Some(payload), &[]).await
    }
}
