//! Regional, redirect-free API client. Only explicit success proves a send.
use crate::net::exchange::{read_bounded, HttpReply, TransportError};
use cmaeg_core::channel::{NativeLarkCredentials, NativeLarkIdentity, NativeLarkReply, Secret};
use cmaeg_lark::native_lark::protocol;
pub use cmaeg_lark::native_lark::protocol::Error;
use futures_util::future::BoxFuture;
use reqwest::{
    header::{HeaderMap, HeaderValue, AUTHORIZATION, CONTENT_TYPE},
    Method, Url,
};
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};
pub trait Transport: Send + Sync {
    fn exchange(
        &self,
        method: Method,
        url: Url,
        headers: HeaderMap,
        body: Vec<u8>,
    ) -> BoxFuture<'_, Result<HttpReply, TransportError>>;
}
struct HttpTransport(reqwest::Client, usize);
impl Transport for HttpTransport {
    fn exchange(
        &self,
        method: Method,
        url: Url,
        headers: HeaderMap,
        body: Vec<u8>,
    ) -> BoxFuture<'_, Result<HttpReply, TransportError>> {
        Box::pin(async move {
            let response = self
                .0
                .request(method, url)
                .headers(headers)
                .body(body)
                .timeout(Duration::from_secs(5))
                .send()
                .await
                .map_err(|_| TransportError::Unavailable)?;
            Ok(HttpReply {
                status: response.status(),
                headers: response.headers().clone(),
                body: read_bounded(response, self.1).await,
            })
        })
    }
}
#[derive(Clone)]
pub struct Client {
    transport: Arc<dyn Transport>,
    response_limit: usize,
}
impl Client {
    pub fn production() -> Result<Self, crate::ConfigError> {
        Self::bounded(64 * 1024)
    }
    pub(crate) fn history_reader() -> Result<Self, crate::ConfigError> {
        Self::bounded(1024 * 1024)
    }
    fn bounded(response_limit: usize) -> Result<Self, crate::ConfigError> {
        let http = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(2))
            .build()
            .map_err(|_| crate::ConfigError::InvalidManagement {
                detail: "cannot configure native Lark client".into(),
            })?;
        Ok(Self {
            transport: Arc::new(HttpTransport(http, response_limit)),
            response_limit,
        })
    }
    pub fn with_transport(mut self, transport: Arc<dyn Transport>) -> Self {
        self.transport = transport;
        self
    }
    pub(super) async fn call(
        &self,
        identity: &NativeLarkIdentity,
        method: Method,
        path: &str,
        token: Option<&Secret>,
        body: Option<Value>,
    ) -> Result<Value, Error> {
        let bytes = protocol::encode_body(body)?;
        let mut headers = HeaderMap::new();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        self.call_bytes(identity, method, path, token, headers, bytes)
            .await
    }
    pub(super) async fn call_bytes(
        &self,
        identity: &NativeLarkIdentity,
        method: Method,
        path: &str,
        token: Option<&Secret>,
        mut headers: HeaderMap,
        bytes: Vec<u8>,
    ) -> Result<Value, Error> {
        identity.validate().map_err(|_| Error::Invalid)?;
        if bytes.len() as u64 > crate::media::outbound::MAX_OUTBOUND_BYTES + 16 * 1024 {
            return Err(Error::Invalid);
        }
        let url = Url::parse(&format!("{}{path}", identity.region.origin()))
            .map_err(|_| Error::Invalid)?;
        if let Some(token) = token {
            let mut value = HeaderValue::from_str(&format!("Bearer {}", token.as_str()))
                .map_err(|_| Error::Invalid)?;
            value.set_sensitive(true);
            headers.insert(AUTHORIZATION, value);
        }
        let response = tokio::time::timeout(
            Duration::from_secs(5),
            self.transport.exchange(method, url, headers, bytes),
        )
        .await
        .map_err(|_| Error::Unconfirmed)?
        .map_err(|_| Error::Unconfirmed)?;
        if response.status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            return Err(Error::RateLimited);
        }
        if response.status != reqwest::StatusCode::OK {
            return Err(Error::Unconfirmed);
        }
        let bytes = response.body.map_err(|_| Error::Unconfirmed)?;
        if bytes.len() > self.response_limit {
            return Err(Error::Unconfirmed);
        }
        protocol::decode_body(&bytes)
    }
    pub(crate) async fn token(
        &self,
        identity: &NativeLarkIdentity,
        credentials: &NativeLarkCredentials,
    ) -> Result<Secret, Error> {
        credentials.validate().map_err(|_| Error::Invalid)?;
        let value = self
            .call(
                identity,
                Method::POST,
                "/open-apis/auth/v3/tenant_access_token/internal",
                None,
                Some(
                    json!({"app_id":identity.app_id,"app_secret":credentials.app_secret.as_str()}),
                ),
            )
            .await?;
        parse_token(&value)
    }
    pub async fn verify_custody(
        &self,
        identity: &NativeLarkIdentity,
        credentials: &NativeLarkCredentials,
    ) -> Result<(), Error> {
        self.verified_token(identity, credentials).await.map(|_| ())
    }
    pub(crate) async fn verified_token(
        &self,
        identity: &NativeLarkIdentity,
        credentials: &NativeLarkCredentials,
    ) -> Result<Secret, Error> {
        let token = self.token(identity, credentials).await?;
        let value = self
            .call(
                identity,
                Method::GET,
                "/open-apis/bot/v3/info",
                Some(&token),
                None,
            )
            .await?;
        verify_bot(&value, identity)?;
        Ok(token)
    }
    pub(crate) async fn send_text(
        &self,
        token: &Secret,
        reply: &NativeLarkReply,
        text: &str,
        uuid: Option<&str>,
    ) -> Result<String, Error> {
        reply.validate().map_err(|_| Error::Invalid)?;
        protocol::check_text(text)?;
        let (kind, content) = crate::delivery::render::lark::content(text, None);
        protocol::check_text_content(&content)?;
        self.send_content(token, reply, kind.as_str(), content, uuid)
            .await
    }
    pub(super) async fn send_content(
        &self,
        token: &Secret,
        reply: &NativeLarkReply,
        kind: &str,
        content: Value,
        uuid: Option<&str>,
    ) -> Result<String, Error> {
        reply.validate().map_err(|_| Error::Invalid)?;
        if uuid.is_some_and(|value| value.is_empty() || value.len() > 50) {
            return Err(Error::Invalid);
        }
        let (path, body) = protocol::send_request_with_uuid(reply, kind, &content, uuid);
        let value = self
            .call(
                &reply.identity,
                Method::POST,
                &path,
                Some(token),
                Some(body),
            )
            .await?;
        protocol::sent_message(&value, reply)
    }
}

fn parse_token(value: &Value) -> Result<Secret, Error> {
    let token = value["tenant_access_token"]
        .as_str()
        .filter(|s| s.len() >= 16 && s.len() <= 4096 && s.bytes().all(|b| (33..=126).contains(&b)))
        .ok_or(Error::Unconfirmed)?;
    if !value["expire"].as_u64().is_some_and(|v| v > 0 && v <= 7200) {
        return Err(Error::Unconfirmed);
    }
    Ok(Secret::new(token))
}

fn verify_bot(value: &Value, identity: &NativeLarkIdentity) -> Result<(), Error> {
    if value["bot"]["open_id"].as_str() != Some(&identity.bot_open_id) {
        return Err(Error::Rejected);
    }
    Ok(())
}

#[cfg(test)]
mod auth_tests {
    use super::*;
    use crate::native_lark::test_support::identity;

    #[test]
    fn tokens_and_bot_identity_preserve_exact_bounds() {
        for length in [16, 4096] {
            assert!(
                parse_token(&json!({"tenant_access_token":"x".repeat(length),"expire":7200}))
                    .is_ok()
            );
        }
        for value in [
            json!({"tenant_access_token":"x".repeat(15),"expire":1}),
            json!({"tenant_access_token":"x".repeat(4097),"expire":1}),
            json!({"tenant_access_token":"x".repeat(16),"expire":0}),
            json!({"tenant_access_token":"x".repeat(16),"expire":7201}),
            json!({"tenant_access_token":"x".repeat(16),"expire":"1"}),
            json!({"tenant_access_token":" ".repeat(16),"expire":1}),
        ] {
            assert!(matches!(parse_token(&value), Err(Error::Unconfirmed)));
        }
        assert!(verify_bot(
            &json!({"bot":{"open_id":identity().bot_open_id}}),
            &identity()
        )
        .is_ok());
        assert_eq!(
            verify_bot(&json!({"bot":{"open_id":"ou_other"}}), &identity()),
            Err(Error::Rejected)
        );
    }
}
