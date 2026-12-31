//! Exact deployment authority for native tool destinations and advertisement aliases.
use crate::{native_endpoint_allowed, NativeEndpointFacts, NativeEndpointIp};
use std::net::IpAddr;

// formal: core — Parse with url::Url and std::net::IpAddr and forward their values to the destination rule. | request_rules::native_endpoint_allowed
pub(super) fn validate_native_endpoint(endpoint: &str) -> Result<(), String> {
    let url = url::Url::parse(endpoint).map_err(|_| "invalid native tools endpoint")?;
    let host = url.host_str();
    let host_ip = host
        .and_then(|host| host.trim_matches(['[', ']']).parse::<IpAddr>().ok())
        .map(|ip| match ip {
            IpAddr::V4(ip) => NativeEndpointIp::V4(ip.octets()),
            IpAddr::V6(ip) => NativeEndpointIp::V6(ip.octets()),
        });
    let facts = NativeEndpointFacts {
        normalized: url.as_str().as_bytes(),
        host,
        host_ip,
        scheme: url.scheme(),
        username: url.username(),
        password: url.password(),
        query: url.query(),
        fragment: url.fragment(),
        port: url.port(),
    };
    if !native_endpoint_allowed(endpoint.as_bytes(), facts) {
        return Err("invalid native tools endpoint".into());
    }
    Ok(())
}
