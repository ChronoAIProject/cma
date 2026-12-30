//! Preserve the deployed online policy until resilience is explicitly enabled.
use super::{bounded, DocumentError, Method, RequestFailure, Response, StorageDocuments};
use crate::rules::{
    legacy_attempts, storage_http_outcome, storage_http_success, StorageHttpOutcome,
    StorageTransport,
};
use serde::Deserialize;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;
use zeroize::Zeroizing;

pub(super) type SerializedToken = Mutex<Option<(Zeroizing<String>, Instant)>>;

impl StorageDocuments {
    // formal: blocked — tokio::sync::Mutex serializes cache access. Instant::now and reqwest token exchange supply expiry and response content, and serde_json decodes the reply. legacy_cached, storage_http_success and token_reply enforce the expiry margin, rejection match and token bounds.
    async fn serialized_token(
        &self,
        rejected: Option<&str>,
    ) -> Result<Zeroizing<String>, DocumentError> {
        let mut guard = self.legacy_token.lock().await;
        if let Some((token, expires)) = guard.as_ref() {
            let remaining = expires.saturating_duration_since(Instant::now()).as_nanos();
            if crate::rules::legacy_cached(remaining, token.as_str(), rejected) {
                return Ok(token.clone());
            }
        }
        let response = self
            .http
            .post(format!("{}/oauth/token", self.config.platform_origin))
            .form(&[
                ("grant_type", "client_credentials"),
                ("client_id", self.config.client_id.as_str()),
                ("client_secret", self.config.client_secret.as_str()),
                ("scope", crate::rules::storage_scope(self.read_only)),
            ])
            .send()
            .await
            .map_err(|_| DocumentError::Unavailable)?;
        if !storage_http_success(response.status().as_u16()) {
            return Err(DocumentError::Unavailable);
        }
        let bytes = bounded(response, 16 * 1024).await?;
        let auth: TokenReply =
            serde_json::from_slice(&bytes).map_err(|_| DocumentError::Unavailable)?;
        crate::rules::token_reply(&auth.access_token, auth.expires_in)?;
        let token = Zeroizing::new(auth.access_token);
        *guard = Some((
            token.clone(),
            Instant::now() + Duration::from_secs(auth.expires_in),
        ));
        Ok(token)
    }
    // formal: blocked — reqwest::RequestBuilder::send returns the first HTTP status and the optional replay response. legacy_attempts and storage_http_outcome decide the attempt budget, acceptance, replay and terminal refusal.
    pub(super) async fn legacy_send(
        &self,
        method: Method,
        url: url::Url,
        body: Option<Vec<u8>>,
    ) -> Result<Response, RequestFailure> {
        let mut token = self.serialized_token(None).await?;
        for replay in legacy_attempts() {
            let mut request = self
                .http
                .request(method.clone(), url.clone())
                .bearer_auth(token.as_str());
            if let Some(body) = &body {
                request = request
                    .header("content-type", "text/markdown; charset=utf-8")
                    .body(body.clone());
            }
            let response = request
                .send()
                .await
                .map_err(|_| DocumentError::Unavailable)?;
            match storage_http_outcome(StorageTransport::Legacy, replay, response.status().as_u16())
            {
                StorageHttpOutcome::Accept => return Ok(response),
                StorageHttpOutcome::Refresh(_) => {
                    token = self.serialized_token(Some(&token)).await?;
                }
                StorageHttpOutcome::Refuse { error, retryable } => {
                    return Err(RequestFailure { error, retryable });
                }
            }
        }
        Err(DocumentError::Unavailable.into())
    }
}
#[derive(Deserialize)]
struct TokenReply {
    access_token: String,
    expires_in: u64,
}
