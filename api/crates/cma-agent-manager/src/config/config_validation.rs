use crate::access_config_decision::{
    canonical_https_origin_valid, http_origin_valid, mongodb_scheme_valid, OriginParts,
};
use crate::config_list_decision::{config_tokens, service_list, ServiceList};
use crate::config_token_order::sorted_unique_config_tokens;
use crate::process_endpoint_decision::EndpointParts;
use crate::proxy_network_decision::{cloudflare_network_refusal, CloudflareRefusal, ProxyNetwork};
use crate::scalar_config_decision::{
    bounded_usize_setting, positive_u32_setting, required_value, unsigned_decimal,
    unsigned_in_range, UnsignedRefusal,
};
use crate::startup_gate_decision::bundle_value;
use ipnet::IpNet;
use layer2_core::ServiceId;
use std::{borrow::Cow, collections::BTreeMap, net::IpAddr, num::NonZeroU32};

// Cloudflare publishes these nets at https://www.cloudflare.com/ips-v4/ and /ips-v6/.
const PINNED_CLOUDFLARE_PROXY_CIDRS: &str = concat!(
    "173.245.48.0/20,103.21.244.0/22,103.22.200.0/22,103.31.4.0/22,",
    "141.101.64.0/18,108.162.192.0/18,190.93.240.0/20,188.114.96.0/20,",
    "197.234.240.0/22,198.41.128.0/17,162.158.0.0/15,104.16.0.0/13,",
    "104.24.0.0/14,172.64.0.0/13,131.0.72.0/22,2400:cb00::/32,",
    "2606:4700::/32,2803:f800::/32,2405:b500::/32,2405:8100::/32,",
    "2a06:98c0::/29,2c0f:f248::/32",
);

// formal: blocked — Distinguish absence from non-Unicode data at the operating-system environment API. | scalar_boundary::network_and_environment_lookup_preserve_boundaries
pub fn strict_env(key: &str) -> Result<Option<String>, String> {
    std::env::var(key).map(Some).or_else(|error| match error {
        std::env::VarError::NotPresent => Ok(None),
        std::env::VarError::NotUnicode(_) => Err(format!("{key} is not valid Unicode")),
    })
}

// formal: blocked — Read the optional setting and apply the proved precedence before returning owned text. | scalar_boundary::configuration_scalar_boundaries
pub fn value_or(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
    key: &str,
    default: &str,
) -> Result<String, String> {
    let configured = lookup(key)?.map(Cow::Owned);
    let selected = bundle_value(configured, Some(Cow::Borrowed(default)))
        .expect("a configuration default was supplied");
    Ok(selected.into_owned())
}

// formal: blocked — Apply Rust's Unicode trim to the lookup result before selecting a nonblank value. | scalar_boundary::configuration_scalar_boundaries
pub fn required(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
    key: &str,
) -> Result<String, String> {
    let value = lookup(key)?;
    let nonblank = value.as_ref().is_some_and(|value| !value.trim().is_empty());
    required_value(value, nonblank).ok_or_else(|| format!("{key} is required"))
}

// formal: blocked — Read the setting, pass its exact bytes to positive_u32_setting, and construct NonZeroU32. | scalar_boundary::configuration_scalar_boundaries
pub fn positive_u32(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
    key: &str,
    default: u32,
    minimum: u32,
) -> Result<NonZeroU32, String> {
    let raw = value_or(lookup, key, &default.to_string())?;
    let positive = positive_u32_setting(raw.as_bytes(), minimum).map_err(|refusal| match refusal {
        UnsignedRefusal::OutsideRange => format!("{key} must be between {minimum} and {}", u32::MAX),
        UnsignedRefusal::Zero => format!("{key} must be positive"),
        UnsignedRefusal::Unrepresentable => format!("{key} must be an unsigned integer"),
    })?;
    Ok(NonZeroU32::new(positive).expect("the bounded scalar must be positive"))
}

// formal: core — Map the unsigned grammar and inclusive bound to distinct errors. | scalar_config_decision::unsigned_in_range
pub fn parse_u64(key: &str, raw: &str, minimum: u64, maximum: u64) -> Result<u64, String> {
    let value = unsigned_decimal(raw.as_bytes(), true)
        .ok_or_else(|| format!("{key} must be an unsigned integer"))?;
    if !unsigned_in_range(value, minimum, maximum) {
        return Err(format!("{key} must be between {minimum} and {maximum}"));
    }
    Ok(value)
}

// formal: core — Report the grammar, width and interval decisions of bounded_usize_setting. | scalar_config_decision::bounded_usize_setting
pub fn parse_usize(key: &str, raw: &str, minimum: usize, maximum: usize) -> Result<usize, String> {
    bounded_usize_setting(raw.as_bytes(), minimum, maximum).map_err(|refusal| match refusal {
        UnsignedRefusal::Unrepresentable => format!("{key} must be an unsigned integer"),
        UnsignedRefusal::OutsideRange => format!("{key} must be between {minimum} and {maximum}"),
        UnsignedRefusal::Zero => unreachable!("the usize rule accepts zero within the interval"),
    })
}

// formal: blocked — Feed config_tokens to IpNet parsing and order its rendered keys with sorted_unique_config_tokens. | scalar_boundary::network_and_environment_lookup_preserve_boundaries
pub fn parse_networks(key: &str, raw: &str) -> Result<Vec<IpNet>, String> {
    let mut parsed = Vec::new();
    for value in config_tokens(raw) {
        let network = value.parse::<IpNet>()
            .map_err(|error| format!("{key} contains invalid network {value:?}: {error}"))?;
        let canonical = network.to_string();
        parsed.push((canonical, network));
    }
    let keys: Vec<_> = parsed.iter().map(|(key, _)| key.as_str()).collect();
    let networks: BTreeMap<_, _> = parsed.iter().map(|(key, net)| (key.as_str(), *net)).collect();
    Ok(sorted_unique_config_tokens(&keys)
        .into_iter()
        .map(|key| networks[key])
        .collect())
}

// formal: core — Apply config_tokens and service_list before the ServiceId projection. | config_list_decision::service_list
pub fn parse_service_ids(key: &str, raw: &str) -> Result<Vec<ServiceId>, String> {
    let values = config_tokens(raw);
    let tokens: Vec<_> = values.iter().map(String::as_str).collect();
    match service_list(&tokens) {
        ServiceList::Invalid(value) => Err(format!("{key} contains invalid service {value:?}")),
        ServiceList::Count => Err(format!("{key} must contain between 1 and 64 services")),
        ServiceList::Valid(values) => Ok(values.into_iter().map(ServiceId::new).collect()),
    }
}

// formal: blocked — Project IpNet identities and endpoint ranges, then apply cloudflare_network_refusal. | scalar_boundary::network_and_environment_lookup_preserve_boundaries
pub fn validate_cloudflare_networks(gfe: &[IpNet], cloudflare: &[IpNet]) -> Result<(), String> {
    let pinned = if cloudflare.is_empty() {
        Vec::new()
    } else {
        parse_networks(
            "build-pinned Cloudflare networks",
            PINNED_CLOUDFLARE_PROXY_CIDRS,
        )
        .expect("the build-pinned Cloudflare networks are valid")
    };
    let gfe: Vec<_> = gfe.iter().map(proxy_network).collect();
    let cloudflare: Vec<_> = cloudflare.iter().map(proxy_network).collect();
    let pinned: Vec<_> = pinned.iter().map(proxy_network).collect();
    match cloudflare_network_refusal(&gfe, &cloudflare, &pinned) {
        None => Ok(()),
        Some(CloudflareRefusal::PinnedSet) => Err(
            "CHRONO_SERVER_CLOUDFLARE_PROXY_CIDRS must be empty or match the build-pinned set".into(),
        ),
        Some(CloudflareRefusal::Overlap) => {
            Err("trusted proxy and Cloudflare networks must not overlap".into())
        }
    }
}

// formal: blocked — Read IpNet's original address, prefix and normalized inclusive endpoints for cloudflare_network_refusal. | scalar_boundary::network_and_environment_lookup_preserve_boundaries
fn proxy_network(network: &IpNet) -> ProxyNetwork {
    let bits = |address| match address {
        IpAddr::V4(ip) => u128::from(ip.to_bits()),
        IpAddr::V6(ip) => ip.to_bits(),
    };
    ProxyNetwork {
        ipv6: network.addr().is_ipv6(),
        address: bits(network.addr()),
        prefix: network.prefix_len(),
        first: bits(network.network()),
        last: bits(network.broadcast()),
    }
}

// formal: blocked — Parse the URL and apply the proved rule to its normalized parts. | access_boundary::origin_and_mongodb_boundaries
pub fn validate_origin(key: &str, value: &str) -> Result<(), String> {
    let url = reqwest::Url::parse(value).map_err(|error| format!("{key} is not a URL: {error}"))?;
    if !http_origin_valid(&origin_parts(&url)) {
        return Err(format!(
            "{key} must be an HTTP(S) origin without credentials or a path"
        ));
    }
    Ok(())
}

// formal: blocked — Parse and serialize the origin with the URL library before comparing it. | access_boundary::origin_and_mongodb_boundaries
pub fn parse_canonical_https_origin(key: &str, raw: &str) -> Result<String, String> {
    let parsed = reqwest::Url::parse(raw)
        .map_err(|_| format!("{key} must be one canonical absolute HTTPS origin"))?;
    // WHATWG URL and HTML define the origin tuple and its ASCII serialization.
    let canonical = parsed.origin().ascii_serialization();
    if !canonical_https_origin_valid(&origin_parts(&parsed), raw, &canonical) {
        return Err(format!("{key} must be one canonical absolute HTTPS origin"));
    }
    Ok(canonical)
}

// formal: blocked — Project URL accessors without changing their normalization. | access_boundary::origin_and_mongodb_boundaries
fn origin_parts(url: &reqwest::Url) -> OriginParts<'_> {
    OriginParts {
        scheme: url.scheme(),
        path: url.path(),
        host_present: url.host_str().is_some(),
        username_empty: url.username().is_empty(),
        password_present: url.password().is_some(),
        query_present: url.query().is_some(),
        fragment_present: url.fragment().is_some(),
    }
}

// formal: core — Convert the two proved prefix matches to the existing configuration refusal. | access_config_decision::mongodb_scheme_valid
pub fn validate_mongodb_uri(value: &str) -> Result<(), String> {
    if mongodb_scheme_valid(value.as_bytes()) {
        Ok(())
    } else {
        Err("CHRONO_MONGODB_URI must use mongodb:// or mongodb+srv://".into())
    }
}

// formal: blocked — Project the URL library's parsed components. | process_config_boundary::endpoint_settings_require_their_existing_destinations
pub(super) fn endpoint_parts(url: &url::Url) -> EndpointParts<'_> {
    EndpointParts {
        scheme: url.scheme(),
        host: url.host_str(),
        username: url.username(),
        password_present: url.password().is_some(),
        query_present: url.query().is_some(),
        fragment_present: url.fragment().is_some(),
    }
}
