//! Exact deployment authority for native tool destinations and advertisement aliases.
use crate::{native_endpoint_allowed, NativeEndpointFacts};

// formal: core — Parse with url::Url and classify numeric hosts with std::net::IpAddr before applying the destination rule. | request_rules::native_endpoint_allowed
pub(super) fn validate_native_endpoint(endpoint: &str) -> Result<(), String> {
    let url = url::Url::parse(endpoint).map_err(|_| "invalid native tools endpoint")?;
    let loopback = url.host_str().is_some_and(|host| {
        host.trim_matches(['[', ']'])
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
    });
    if !native_endpoint_allowed(NativeEndpointFacts {
        bytes: endpoint.len(),
        canonical: url.as_str() == endpoint,
        has_host: url.host_str().is_some(),
        https: url.scheme() == "https",
        http: url.scheme() == "http",
        loopback,
        has_username: !url.username().is_empty(),
        has_password: url.password().is_some(),
        has_query: url.query().is_some(),
        has_fragment: url.fragment().is_some(),
        zero_port: url.port() == Some(0),
    }) {
        return Err("invalid native tools endpoint".into());
    }
    Ok(())
}
