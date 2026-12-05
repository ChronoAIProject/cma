use super::{AuthMode, StartupConfig};

struct Inputs<'a> {
    auth: &'a AuthMode,
    service_id: Option<&'a str>,
    resource: Option<&'a str>,
    proxy: bool,
    issuer: Option<&'a str>,
    jwks_url: Option<&'a str>,
    audience: Option<&'a str>,
}

pub(super) fn validate(config: &StartupConfig) -> Result<(), String> {
    let inputs = match config {
        StartupConfig::Execution(config) => Inputs {
            auth: &config.auth_mode,
            service_id: config.nyxid_service_id.as_deref(),
            resource: config.nyxid_oauth_api_resource.as_deref(),
            proxy: config.features.nyxid_proxy,
            issuer: config.nyxid_proxy_issuer.as_deref(),
            jwks_url: config.nyxid_proxy_jwks_url.as_deref(),
            audience: config.nyxid_proxy_audience.as_deref(),
        },
        StartupConfig::BackendFree(config) => Inputs {
            auth: &config.authentication.auth_mode,
            service_id: config.nyxid_service_id.as_deref(),
            resource: config.nyxid_oauth_api_resource.as_deref(),
            proxy: config.nyxid_proxy,
            issuer: config.nyxid_proxy_issuer.as_deref(),
            jwks_url: config.nyxid_proxy_jwks_url.as_deref(),
            audience: config.nyxid_proxy_audience.as_deref(),
        },
    };
    if let AuthMode::Provider {
        base_url,
        client_id,
        ..
    } = inputs.auth
    {
        spelling("CHRONO_NYXID_BASE_URL", base_url)?;
        if client_id.trim() != client_id || client_id.chars().any(char::is_control) {
            return Err(
                "CHRONO_NYXID_CLIENT_ID must not have boundary whitespace or control characters"
                    .into(),
            );
        }
        if inputs.service_id.is_some_and(|id| {
            id.len() > 256 || id.chars().any(|c| c.is_whitespace() || c.is_control())
        }) {
            return Err("CHRONO_NYXID_SERVICE_ID must be at most 256 bytes without whitespace or control characters".into());
        }
    }
    if let Some(resource) = inputs.resource {
        spelling("CHRONO_NYXID_OAUTH_API_RESOURCE", resource)?;
    }
    if !inputs.proxy {
        return Ok(());
    }
    if !matches!(inputs.auth, AuthMode::Provider { .. }) {
        return Err("NyxID proxy authentication requires provider auth".into());
    }
    if inputs.service_id.is_none() {
        return Err("CHRONO_NYXID_SERVICE_ID is required".into());
    }
    endpoint("CHRONO_NYXID_PROXY_ISSUER", inputs.issuer)?;
    endpoint("CHRONO_NYXID_PROXY_JWKS_URL", inputs.jwks_url)?;
    if inputs.audience.is_some_and(|raw| {
        raw.trim().is_empty()
            || raw.trim() != raw
            || raw.len() > 2048
            || raw.chars().any(char::is_control)
    }) {
        return Err("CHRONO_NYXID_PROXY_AUDIENCE must be nonblank, unpadded, at most 2048 bytes and without control characters".into());
    }
    Ok(())
}

fn raw_http_url(raw: &str, allow_http: bool) -> bool {
    if raw.is_empty()
        || raw
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
    {
        return false;
    }
    raw.split_once("://").is_some_and(|(scheme, rest)| {
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        (scheme.eq_ignore_ascii_case("https")
            || (allow_http && scheme.eq_ignore_ascii_case("http")))
            && !authority.is_empty()
            && !authority.contains('@')
    })
}

fn spelling(key: &str, raw: &str) -> Result<(), String> {
    if !raw_http_url(raw, true) {
        return Err(format!(
            "{key} must be an explicit HTTP(S) URL without whitespace, controls, backslashes or userinfo"
        ));
    }
    Ok(())
}

fn endpoint(key: &str, raw: Option<&str>) -> Result<(), String> {
    let raw = raw
        .filter(|raw| !raw.trim().is_empty())
        .ok_or_else(|| format!("{key} is required"))?;
    let invalid = || {
        format!(
            "{key} must be an HTTPS or loopback HTTP URL without credentials, query or fragment"
        )
    };
    if !raw_http_url(raw, true) {
        return Err(invalid());
    }
    let url = reqwest::Url::parse(raw).map_err(|_| invalid())?;
    let loopback = url.host().is_some_and(|host| match host {
        url::Host::Domain(host) => host == "localhost",
        url::Host::Ipv4(ip) => ip.is_loopback(),
        url::Host::Ipv6(ip) => ip.is_loopback(),
    });
    if url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || !(url.scheme() == "https" || (url.scheme() == "http" && loopback))
    {
        return Err(invalid());
    }
    Ok(())
}
