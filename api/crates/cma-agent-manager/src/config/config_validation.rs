use crate::access_config_decision::{
    canonical_https_origin_valid, http_origin_valid, mongodb_scheme_valid, OriginParts,
};
use crate::process_endpoint_decision::EndpointParts;
use crate::scalar_config_decision::{
    required_value, service_id_count_valid, service_id_token_valid, unsigned_decimal,
    unsigned_in_range,
};
use crate::startup_gate_decision::bundle_value;
use ipnet::IpNet;
use layer2_core::ServiceId;
use std::{borrow::Cow, collections::BTreeSet, num::NonZeroU32};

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

// formal: blocked — Read the scalar and convert the parsed result to a standard NonZeroU32. | scalar_boundary::configuration_scalar_boundaries
pub fn positive_u32(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
    key: &str,
    default: u32,
    minimum: u32,
) -> Result<NonZeroU32, String> {
    let value = parse_u64(
        key,
        &value_or(lookup, key, &default.to_string())?,
        u64::from(minimum),
        u64::from(u32::MAX),
    )? as u32;
    NonZeroU32::new(value).ok_or_else(|| format!("{key} must be positive"))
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

// formal: blocked — Apply the platform's usize conversion before checking the configured range. | scalar_boundary::configuration_scalar_boundaries
pub fn parse_usize(key: &str, raw: &str, minimum: usize, maximum: usize) -> Result<usize, String> {
    let value = unsigned_decimal(raw.as_bytes(), true)
        .and_then(|value| usize::try_from(value).ok())
        .ok_or_else(|| format!("{key} must be an unsigned integer"))?;
    if !unsigned_in_range(value as u64, minimum as u64, maximum as u64) {
        return Err(format!("{key} must be between {minimum} and {maximum}"));
    }
    Ok(value)
}

// formal: blocked — Parse addresses with IpNet, then sort and deduplicate their normalized representations. | scalar_boundary::network_and_environment_lookup_preserve_boundaries
pub fn parse_networks(key: &str, raw: &str) -> Result<Vec<IpNet>, String> {
    let mut networks = raw
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| {
            value
                .parse::<IpNet>()
                .map_err(|error| format!("{key} contains invalid network {value:?}: {error}"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    networks.sort_by_key(ToString::to_string);
    networks.dedup();
    Ok(networks)
}

// formal: blocked — Split, trim and deduplicate text using the proved token and distinct-count checks. | scalar_boundary::service_id_boundaries
pub fn parse_service_ids(key: &str, raw: &str) -> Result<Vec<ServiceId>, String> {
    let values = raw
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| {
            if !service_id_token_valid(value.as_bytes()) {
                Err(format!("{key} contains invalid service {value:?}"))
            } else {
                Ok(value.to_owned())
            }
        })
        .collect::<Result<BTreeSet<_>, _>>()?;
    if !service_id_count_valid(values.len()) {
        return Err(format!("{key} must contain between 1 and 64 services"));
    }
    Ok(values.into_iter().map(ServiceId::new).collect())
}

// formal: blocked — Compare the pinned IP network list and use the IP library to test network overlap. | scalar_boundary::network_and_environment_lookup_preserve_boundaries
pub fn validate_cloudflare_networks(gfe: &[IpNet], cloudflare: &[IpNet]) -> Result<(), String> {
    if !cloudflare.is_empty() {
        let pinned = parse_networks(
            "build-pinned Cloudflare networks",
            PINNED_CLOUDFLARE_PROXY_CIDRS,
        )
        .expect("the build-pinned Cloudflare networks are valid");
        if cloudflare != pinned {
            return Err(
                "CHRONO_SERVER_CLOUDFLARE_PROXY_CIDRS must be empty or match the build-pinned set"
                    .into(),
            );
        }
    }
    if gfe.iter().any(|left| {
        cloudflare
            .iter()
            .any(|right| left.contains(&right.network()) || right.contains(&left.network()))
    }) {
        return Err("trusted proxy and Cloudflare networks must not overlap".into());
    }
    Ok(())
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
