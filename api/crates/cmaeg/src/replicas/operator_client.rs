use super::{drain, operator_auth, operator_http};
use crate::effective_config::{self as capture, registry};
use cmaeg_core::seal::MasterKeyRing;
use std::{net::SocketAddr, time::Duration};
use url::{Host, Url};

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

    fn loopback(&self) -> bool {
        match self.0.host() {
            Some(Host::Ipv4(ip)) => ip.is_loopback(),
            Some(Host::Ipv6(ip)) => ip.is_loopback(),
            Some(Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
            None => false,
        }
    }
}

pub(super) struct Config {
    keys: MasterKeyRing,
    origin: String,
    target: Target,
}

impl Config {
    pub fn from_env(target: Option<Target>) -> Result<Self, &'static str> {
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
        })
    }

    pub fn request(
        &self,
        client: &reqwest::Client,
        path: &str,
        body: Vec<u8>,
    ) -> Result<reqwest::RequestBuilder, &'static str> {
        let unavailable = "operator authentication unavailable";
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        let token = if self.target.loopback() {
            let port = self.target.0.port_or_known_default().ok_or(unavailable)?;
            if path == drain::PATH {
                drain::ticket(&self.keys, port, &self.origin, now)?
            } else {
                operator_http::ticket(&self.keys, &self.origin, port, &body, now)
                    .map_err(|_| unavailable)?
            }
        } else {
            operator_auth::ticket(&self.keys, &self.origin, path, &body, now)
                .map_err(|_| unavailable)?
        };
        let mut url = self.target.0.clone();
        url.set_path(path);
        Ok(client
            .post(url)
            .bearer_auth(token)
            .header("content-type", "application/json")
            .body(body))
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
