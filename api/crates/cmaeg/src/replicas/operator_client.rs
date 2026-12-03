use super::{drain, operator_auth, operator_http};
use crate::effective_config::{self as capture, registry};
use cmaeg_core::seal::MasterKeyRing;
use std::{net::SocketAddr, time::Duration};
use url::Url;

pub(super) struct Target(Url);

impl Target {
    pub fn parse(value: &str) -> Result<Self, &'static str> {
        let invalid =
            "target-url must be an HTTP(S) origin without credentials, path, query or fragment";
        let url = Url::parse(value).map_err(|_| invalid)?;
        if !matches!(url.scheme(), "http" | "https")
            || url.host().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.path() != "/"
            || url.query().is_some()
            || url.fragment().is_some()
            || url.port_or_known_default() == Some(0)
        {
            return Err(invalid);
        }
        Ok(Self(url))
    }
}

pub(super) struct Config {
    keys: MasterKeyRing,
    origin: String,
    target: Target,
    use_v2: bool,
}

impl Config {
    pub fn from_env(target: Option<Target>) -> Result<Self, &'static str> {
        let use_v2 = target.is_some();
        let invalid = "operator configuration invalid";
        let spec = crate::config::secrets::read(
            &registry::CMAEG_MASTER_KEYS,
            &registry::CMAEG_MASTER_KEYS_FILE,
        )
        .map_err(|_| invalid)?;
        let keys = MasterKeyRing::parse(&spec).map_err(|_| invalid)?;
        let origin = capture::protected(&registry::CMAEG_PUBLIC_URL).map_err(|_| invalid)?;
        let origin = crate::config::validate_origin(crate::config::CMAEG_PUBLIC_URL, &origin)
            .map_err(|_| invalid)?;
        let target = match target {
            Some(target) => target,
            None => {
                let input = capture::unicode(&registry::CMAEG_LISTEN);
                let source = capture::origin(&input);
                let listen: SocketAddr = input
                    .unwrap_or_else(|_| "0.0.0.0:8090".into())
                    .parse()
                    .map_err(|_| invalid)?;
                capture::masked(&registry::CMAEG_LISTEN, source);
                let host = if listen.is_ipv6() {
                    "[::1]"
                } else {
                    "127.0.0.1"
                };
                Target::parse(&format!("http://{host}:{}", listen.port()))?
            }
        };
        Ok(Self {
            keys,
            origin,
            target,
            use_v2,
        })
    }

    pub async fn request(
        &self,
        client: &reqwest::Client,
        path: &str,
        body: Vec<u8>,
    ) -> Result<reqwest::RequestBuilder, &'static str> {
        let unavailable = "operator authentication unavailable";
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        let token = if self.use_v2 {
            let challenge = self.challenge(client, path, now).await?;
            operator_auth::ticket(
                &self.keys,
                &self.origin,
                path,
                &body,
                time::OffsetDateTime::now_utc().unix_timestamp(),
                &challenge,
            )
            .map_err(|_| unavailable)?
        } else {
            let port = self.target.0.port_or_known_default().ok_or(unavailable)?;
            if path == drain::PATH {
                drain::ticket(&self.keys, port, &self.origin, now)?
            } else {
                operator_http::ticket(&self.keys, &self.origin, port, &body, now)
                    .map_err(|_| unavailable)?
            }
        };
        Ok(self.authenticated_request(client, path, body, token))
    }

    fn authenticated_request(
        &self,
        client: &reqwest::Client,
        path: &str,
        body: Vec<u8>,
        token: String,
    ) -> reqwest::RequestBuilder {
        let mut url = self.target.0.clone();
        url.set_path(path);
        client
            .post(url)
            .bearer_auth(token)
            .header("content-type", "application/json")
            .body(body)
    }

    async fn challenge(
        &self,
        client: &reqwest::Client,
        path: &str,
        now: i64,
    ) -> Result<operator_auth::Challenge, &'static str> {
        let unavailable = "operator challenge unavailable";
        let token = operator_auth::challenge_request(&self.keys, &self.origin, path, now)
            .map_err(|_| unavailable)?;
        let mut url = self.target.0.clone();
        url.set_path(&format!("{path}/challenge"));
        let mut response = client
            .post(url)
            .bearer_auth(token)
            .send()
            .await
            .map_err(|_| unavailable)?;
        if response.status() != reqwest::StatusCode::OK
            || response
                .content_length()
                .is_some_and(|length| length > 1024)
        {
            return Err(unavailable);
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| unavailable)? {
            if bytes.len() + chunk.len() > 1024 {
                return Err(unavailable);
            }
            bytes.extend_from_slice(&chunk);
        }
        let challenge: operator_auth::Challenge =
            serde_json::from_slice(&bytes).map_err(|_| unavailable)?;
        if !challenge.valid_at(time::OffsetDateTime::now_utc().unix_timestamp()) {
            return Err(unavailable);
        }
        Ok(challenge)
    }
}

pub(super) fn client() -> Result<reqwest::Client, &'static str> {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(2))
        .timeout(Duration::from_secs(25))
        .build()
        .map_err(|_| "operator client unavailable")
}

#[cfg(test)]
#[path = "operator_client_tests.rs"]
mod tests;
