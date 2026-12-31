use axum::http::Uri;
use cma_runtime::proxy_path::unsafe_path;
use cma_runtime::upstream_route::{
    managed_query_pair, platform_endpoint, platform_path, select_platform_service, PlatformPath,
    PlatformService,
};

use crate::failure::{Result, RuntimeError};

#[derive(Clone)]
pub(crate) struct TargetBase {
    url: url::Url,
    base_path: String,
}

impl TargetBase {
    pub(super) fn is_https(&self) -> bool {
        self.url.scheme() == "https"
    }

    pub(crate) fn parse(value: &str) -> Result<Self> {
        let url = url::Url::parse(value).map_err(|_| invalid())?;
        if !matches!(url.scheme(), "http" | "https")
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || unsafe_path(url.path())
        {
            return Err(invalid());
        }
        let base_path = url.path().trim_end_matches('/').to_string();
        Ok(Self { url, base_path })
    }

    pub(crate) fn join(&self, uri: &Uri) -> Result<url::Url> {
        if unsafe_path(uri.path()) {
            return Err(RuntimeError::rejected(
                "proxy_path_invalid",
                "request path is outside the configured upstream",
            ));
        }
        let mut target = self.url.clone();
        let joined = format!("{}/{}", self.base_path, uri.path().trim_start_matches('/'));
        target.set_path(&joined);
        target.set_query(uri.query());
        let prefix = format!("{}/", self.base_path);
        if target.path() != self.base_path && !target.path().starts_with(&prefix) {
            return Err(RuntimeError::rejected(
                "proxy_path_invalid",
                "request path is outside the configured upstream",
            ));
        }
        Ok(target)
    }

    pub(crate) fn join_github(
        &self,
        uri: &Uri,
        route: &cma_runtime_wire::runtime::GithubCredentialRoute,
    ) -> Result<url::Url> {
        let prefix = self
            .base_path
            .strip_suffix("/s/api-github")
            .ok_or_else(invalid)?;
        self.join_selected(
            uri,
            format!("{prefix}/{}", route.catalog_id),
            &route.service_id,
        )
    }

    // formal: blocked — http::Uri and url::Url materialize the exact platform_path, select_platform_service and platform_endpoint plans. | platform_route_path_contract
    pub(crate) fn join_selected_platform(
        &self,
        uri: &Uri,
        route: &cma_runtime_wire::runtime::GithubCredentialRoute,
    ) -> Result<url::Url> {
        let (named, selector, suffix, query) = match platform_path(uri.path(), uri.query()) {
            PlatformPath::Ordinary => return self.join(uri),
            PlatformPath::Unproved => return Err(unproved_service()),
            PlatformPath::Selected {
                named,
                selector,
                suffix,
                query,
            } => (named, selector, suffix, query),
        };
        let services: Vec<_> = route
            .other_services
            .iter()
            .map(|service| PlatformService {
                slug: &service.slug,
                service_id: &service.service_id,
                catalog: service.catalog_id.as_deref(),
            })
            .collect();
        let selected = select_platform_service(
            selector,
            named,
            (&route.catalog_id, &route.service_id),
            &services,
        )
        .ok_or_else(unproved_service)?;
        let (base, endpoint) = platform_endpoint(
            self.base_path.as_bytes(),
            &selected,
            suffix,
            query.map(str::as_bytes),
        );
        let endpoint = std::str::from_utf8(&endpoint).map_err(|_| unproved_service())?;
        self.join_selected(
            &endpoint.parse().map_err(|_| unproved_service())?,
            String::from_utf8(base).map_err(|_| unproved_service())?,
            selected.service_id,
        )
    }

    // formal: blocked — url::Url decodes the query pairs and appends the exact managed_query_pair. | managed_query_pair_contract
    fn join_selected(&self, uri: &Uri, base_path: String, service_id: &str) -> Result<url::Url> {
        let mut target = Self {
            url: self.url.clone(),
            base_path,
        }
        .join(uri)?;
        let keys: Vec<_> = target.query_pairs().map(|(key, _)| key).collect();
        let key_bytes: Vec<_> = keys.iter().map(|key| key.as_bytes()).collect();
        let Some((key, value)) = managed_query_pair(&key_bytes, service_id) else {
            return Err(RuntimeError::rejected(
                "proxy_github_selector_supplied",
                "service connection selection is managed by the Sandbox",
            ));
        };
        target.query_pairs_mut().append_pair(key, value);
        Ok(target)
    }
}

fn unproved_service() -> RuntimeError {
    RuntimeError::rejected(
        "proxy_service_route_unproved",
        "the scoped credential has no proved route for this platform service",
    )
}

fn invalid() -> RuntimeError {
    RuntimeError::rejected(
        "proxy_upstream_invalid",
        "configured proxy upstream is not a safe HTTP URL",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recursive_path_navigation_is_refused() {
        let base = TargetBase::parse("https://example.test/api/v1/proxy/s/service").unwrap();
        assert!(base.join(&"/models?limit=1".parse().unwrap()).is_ok());
        for path in ["/../secret", "/%2e%2e/secret", "/%252e%252e/secret"] {
            assert!(
                base.join(&path.parse().unwrap()).is_err(),
                "accepted {path}"
            );
        }
    }
}
