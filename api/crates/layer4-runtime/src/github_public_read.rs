use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{header, request::Parts, HeaderValue, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::Url;
use serde_json::Value;

pub(super) const HOST: &str = "api.github.com";
const ORIGIN: &str = "https://api.github.com";
const MAX_JSON_BYTES: usize = 4 * 1024 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, PartialEq, Eq)]
pub(super) struct PublicRead<'a> {
    owner: &'a str,
    repository: &'a str,
    resource: Resource<'a>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Resource<'a> {
    Repository,
    Releases {
        page: Option<u32>,
        per_page: Option<u32>,
    },
    Latest,
    Tagged(&'a str),
}

impl<'a> PublicRead<'a> {
    pub(super) fn classify(parts: &'a Parts, body: &[u8]) -> Option<Self> {
        if parts.method != Method::GET
            || !body.is_empty()
            || parts.headers.contains_key(header::TRANSFER_ENCODING)
            || parts.headers.contains_key(header::RANGE)
            || !crate::github_proxy::public_cli_identity(&parts.headers)
            || !host_matches(&parts.headers)
            || !canonical_uri(&parts.uri)
        {
            return None;
        }
        Self::parse(&parts.uri)
    }

    fn parse(uri: &'a Uri) -> Option<Self> {
        let mut path = uri.path().strip_prefix("/repos/")?.split('/');
        let owner = path.next().filter(|value| identifier(value, 39, b"-"))?;
        let repository = path.next().filter(|value| identifier(value, 100, b"-_."))?;
        let resource = match (path.next(), path.next(), path.next(), path.next()) {
            (None, None, None, None) if uri.query().is_none() => Resource::Repository,
            (Some("releases"), None, None, None) => pagination(uri.query())?,
            (Some("releases"), Some("latest"), None, None) if uri.query().is_none() => {
                Resource::Latest
            }
            (Some("releases"), Some("tags"), Some(tag), None)
                if uri.query().is_none() && identifier(tag, 128, b"-_.+") =>
            {
                Resource::Tagged(tag)
            }
            _ => return None,
        };
        Some(Self {
            owner,
            repository,
            resource,
        })
    }

    fn url(&self, origin: &Url) -> Url {
        let mut url = origin.clone();
        {
            let mut path = url
                .path_segments_mut()
                .expect("GitHub API is a hierarchical URL");
            path.extend(["repos", self.owner, self.repository]);
            match &self.resource {
                Resource::Repository => {}
                Resource::Releases { .. } => {
                    path.push("releases");
                }
                Resource::Latest => {
                    path.extend(["releases", "latest"]);
                }
                Resource::Tagged(tag) => {
                    path.extend(["releases", "tags", tag]);
                }
            }
        }
        if let Resource::Releases { page, per_page } = self.resource {
            if page.is_none() && per_page.is_none() {
                return url;
            }
            let mut query = url.query_pairs_mut();
            query.clear();
            if let Some(page) = page {
                query.append_pair("page", &page.to_string());
            }
            if let Some(per_page) = per_page {
                query.append_pair("per_page", &per_page.to_string());
            }
        }
        url
    }
}

fn host_matches(headers: &axum::http::HeaderMap) -> bool {
    let mut hosts = headers.get_all(header::HOST).iter();
    hosts.next().is_some_and(|value| value == HOST) && hosts.next().is_none()
}

fn canonical_uri(uri: &Uri) -> bool {
    match (uri.scheme_str(), uri.authority()) {
        (None, None) => true,
        (Some("https"), Some(authority)) => authority.as_str() == HOST,
        _ => false,
    }
}

fn identifier(value: &str, max: usize, punctuation: &[u8]) -> bool {
    !value.is_empty()
        && value.len() <= max
        && !matches!(value, "." | "..")
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || punctuation.contains(&byte))
}

fn pagination(query: Option<&str>) -> Option<Resource<'_>> {
    let mut page = None;
    let mut per_page = None;
    if let Some(query) = query {
        for field in query.split('&') {
            let (key, raw) = field.split_once('=')?;
            let value: u32 = raw.parse().ok()?;
            if value == 0 || raw.starts_with('0') || !raw.bytes().all(|byte| byte.is_ascii_digit())
            {
                return None;
            }
            match key {
                "page" if page.is_none() && value <= 100_000 => page = Some(value),
                "per_page" if per_page.is_none() && value <= 100 => per_page = Some(value),
                _ => return None,
            }
        }
    }
    Some(Resource::Releases { page, per_page })
}

#[derive(Clone)]
pub(crate) struct Client {
    http: reqwest::Client,
    origin: Url,
    in_flight: Arc<tokio::sync::Semaphore>,
}

impl Client {
    pub(super) fn new() -> Self {
        Self {
            http: http_client()
                .dns_resolver(Arc::new(PublicGithubDns))
                .build()
                .expect("public GitHub HTTP client builds"),
            origin: ORIGIN.parse().expect("static GitHub API URL"),
            in_flight: Arc::new(tokio::sync::Semaphore::new(4)),
        }
    }

    #[cfg(test)]
    pub(crate) fn fixture(origin: Url) -> Self {
        Self {
            http: http_client().build().unwrap(),
            origin,
            in_flight: Arc::new(tokio::sync::Semaphore::new(4)),
        }
    }

    pub(super) async fn read(&self, read: PublicRead<'_>) -> Response {
        let Ok(_permit) = self.in_flight.try_acquire() else {
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                "public GitHub request limit",
            )
                .into_response();
        };
        match self.fetch(&read).await {
            Ok(response) => {
                tracing::debug!(status = %response.status(), "public GitHub metadata read");
                response
            }
            Err(error) => {
                tracing::warn!(reason = error, "public GitHub metadata read failed");
                (
                    StatusCode::BAD_GATEWAY,
                    "public GitHub metadata unavailable",
                )
                    .into_response()
            }
        }
    }

    async fn fetch(&self, read: &PublicRead<'_>) -> Result<Response, &'static str> {
        let mut response = self
            .http
            .get(read.url(&self.origin))
            .header(header::ACCEPT, "application/vnd.github+json")
            .send()
            .await
            .map_err(|_| "request_failed")?;
        match response.status() {
            StatusCode::OK => {}
            StatusCode::FORBIDDEN
                if response
                    .headers()
                    .get("x-ratelimit-remaining")
                    .is_some_and(|value| value == "0") =>
            {
                return Ok(
                    (StatusCode::TOO_MANY_REQUESTS, "public GitHub rate limit").into_response()
                );
            }
            StatusCode::TOO_MANY_REQUESTS => {
                return Ok(
                    (StatusCode::TOO_MANY_REQUESTS, "public GitHub rate limit").into_response()
                );
            }
            status @ (StatusCode::NOT_FOUND | StatusCode::FORBIDDEN) => {
                return Ok((
                    status,
                    "public GitHub metadata not available for this repository",
                )
                    .into_response());
            }
            status if status.is_redirection() => return Err("redirect_refused"),
            _ => return Err("unexpected_status"),
        }
        let next = Self::next_page(read, response.headers());
        let media = response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split(';').next());
        if media != Some("application/json")
            || response
                .content_length()
                .is_some_and(|size| size > MAX_JSON_BYTES as u64)
        {
            return Err("response_not_bounded_json");
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| "read_failed")? {
            if chunk.len() > MAX_JSON_BYTES - body.len() {
                return Err("response_not_bounded_json");
            }
            body.extend_from_slice(&chunk);
        }
        let mut json: Value = serde_json::from_slice(&body).map_err(|_| "invalid_json")?;
        match &read.resource {
            Resource::Repository => {
                let repo = json.as_object_mut().ok_or("invalid_repository")?;
                if repo.get("private") != Some(&Value::Bool(false)) {
                    return Ok(StatusCode::NOT_FOUND.into_response());
                }
                repo.remove("permissions");
                repo.remove("role_name");
            }
            Resource::Releases { .. } if !json.is_array() => return Err("invalid_releases"),
            Resource::Latest | Resource::Tagged(_) if !json.is_object() => {
                return Err("invalid_release");
            }
            _ => {}
        }
        let body = serde_json::to_vec(&json).map_err(|_| "invalid_json")?;
        let mut result = (
            [(header::CONTENT_TYPE, "application/json")],
            Body::from(body),
        )
            .into_response();
        if let Some(next) = next {
            result.headers_mut().insert(header::LINK, next);
        }
        Ok(result)
    }

    fn next_page(current: &PublicRead<'_>, headers: &axum::http::HeaderMap) -> Option<HeaderValue> {
        let Resource::Releases { page, per_page } = current.resource else {
            return None;
        };
        let value = headers.get(header::LINK)?.to_str().ok()?;
        if value.len() > 4096 {
            return None;
        }
        let destination = value.split(',').find_map(|link| {
            let (target, relation) = link.trim().split_once("; ")?;
            (relation == r#"rel="next""#).then_some(target)
        })?;
        let uri: Uri = destination
            .strip_prefix('<')?
            .strip_suffix('>')?
            .parse()
            .ok()?;
        if !canonical_uri(&uri) || uri.authority().is_none() {
            return None;
        }
        let next = PublicRead::parse(&uri)?;
        let Resource::Releases {
            page: Some(next_page),
            per_page: next_size,
        } = next.resource
        else {
            return None;
        };
        if next.owner != current.owner
            || next.repository != current.repository
            || next_page != page.unwrap_or(1).checked_add(1)?
            || next_size != per_page
        {
            return None;
        }
        HeaderValue::from_str(&format!(
            r#"<{}>; rel="next""#,
            next.url(&ORIGIN.parse().expect("static GitHub API URL"))
        ))
        .ok()
    }
}

fn http_client() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .no_proxy()
        .user_agent("CMA-public-github/1.0")
        .timeout(REQUEST_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
}

struct PublicGithubDns;

impl Resolve for PublicGithubDns {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            if name.as_str() != HOST {
                return Err(std::io::Error::other("invalid public GitHub host").into());
            }
            let addresses = tokio::net::lookup_host((HOST, 443))
                .await?
                .take(33)
                .collect::<Vec<SocketAddr>>();
            if addresses.is_empty()
                || addresses.len() > 32
                || !addresses.iter().all(|address| public_ip(address.ip()))
            {
                return Err(std::io::Error::other("GitHub address is not public").into());
            }
            Ok(Box::new(addresses.into_iter()) as Addrs)
        })
    }
}

fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !(ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_multicast()
                || a == 0
                || a >= 240
                || (a == 100 && (64..=127).contains(&b))
                || (a == 192 && b == 0 && matches!(c, 0 | 2))
                || (a == 198 && (b == 18 || b == 19 || (b == 51 && c == 100)))
                || (a == 203 && b == 0 && c == 113))
        }
        IpAddr::V6(ip) => {
            let words = ip.segments();
            words[0] & 0xe000 == 0x2000
                && words[0] != 0x2002
                && !(words[0] == 0x2001 && (words[1] < 0x200 || words[1] == 0xdb8))
                && words[0] != 0x3fff
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::Request;

    #[test]
    fn classifies_only_bounded_public_metadata_gets() {
        for target in [
            "/repos/cli/cli",
            "/repos/team/repo-name/releases",
            "/repos/team/repo-name/releases?per_page=100&page=2",
            "https://api.github.com/repos/team/repo-name/releases/latest",
            "/repos/team/repo-name/releases/tags/v1.0.0-rc.1",
        ] {
            let (parts, ()) = Request::builder()
                .uri(target)
                .header(header::HOST, HOST)
                .body(())
                .unwrap()
                .into_parts();
            assert!(PublicRead::classify(&parts, &[]).is_some(), "{target}");
        }
        for target in [
            "/repos/team/private/contents",
            "/repos/team/repo/issues",
            "/repos/team/repo/releases/assets/7",
            "/repos/team/repo/releases?per_page=101",
            "/repos/team/repo/releases?page=1&page=2",
            "/repos/team/repo/releases?per_page=001",
            "/repos/team/repo/releases?via=connection",
            "/repos/team/repo/releases?_nyxid_via=connection",
            "/repos/team/repo?permissions=push",
            "/repos/team/repo/releases/tags/v1%2Ftest",
            "/repos/team/%2e%2e",
            "/repos/team/..",
            "https://api.github.com:444/repos/team/repo",
            "http://api.github.com/repos/team/repo",
            "https://other.example/repos/team/repo",
            "/graphql",
        ] {
            let (parts, ()) = Request::builder()
                .uri(target)
                .header(header::HOST, HOST)
                .body(())
                .unwrap()
                .into_parts();
            assert!(PublicRead::classify(&parts, &[]).is_none(), "{target}");
        }

        for method in [Method::GET, Method::HEAD, Method::POST, Method::DELETE] {
            let (parts, ()) = Request::builder()
                .method(method.clone())
                .uri("/repos/team/repo")
                .header(header::HOST, HOST)
                .body(())
                .unwrap()
                .into_parts();
            assert!(PublicRead::classify(&parts, b"nonempty").is_none());
            assert_eq!(
                PublicRead::classify(&parts, &[]).is_some(),
                method == Method::GET
            );
        }
    }

    #[test]
    fn public_dns_refuses_local_and_reserved_addresses() {
        for address in [
            "127.0.0.1",
            "10.0.0.1",
            "169.254.1.1",
            "100.64.0.1",
            "192.0.2.1",
            "::1",
            "::ffff:127.0.0.1",
            "fe80::1",
            "2001:db8::1",
        ] {
            assert!(!public_ip(address.parse().unwrap()), "{address}");
        }
        for address in ["1.1.1.1", "2606:4700:4700::1111"] {
            assert!(public_ip(address.parse().unwrap()), "{address}");
        }
    }
}
