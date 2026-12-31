//! CMAEG management transport and its externally reachable callback origin.

use crate::{config_list_decision::config_comma_fields, domain_config_decision::nonempty_setting};
use crate::gateway_config_decision::{
    gateway_address_plan, gateway_origin_end, gateway_public_api_base_valid, GatewayAddressPlan,
    GatewayHost,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewayConfig {
    pub base_url: String,
    pub public_url: String,
    pub public_api_url: String,
    pub public_api_aliases: Vec<String>,
    /// Writers stay off until both services and rollback readers are compatible.
    pub binding_preparation_enabled: bool,
    pub conversation_reset_enabled: bool,
}
impl GatewayConfig {
    // formal: blocked — The setting lookup and URL parser feed nonempty_setting, gateway_address_plan and gateway_origin_end. | process_config_boundary::gateway_and_relay_keep_exact_route_policies
    pub fn from_lookup(
        lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
    ) -> Result<Option<Self>, String> {
        let binding_preparation_enabled = crate::feature_validation::strict_switch(
            lookup("CHRONO_CMAEG_BINDING_PREPARATION_ENABLED")?.as_deref(),
            false,
        )
        .ok_or("CHRONO_CMAEG_BINDING_PREPARATION_ENABLED must be true or false")?;
        let conversation_reset_enabled = crate::feature_validation::strict_switch(
            lookup("CHRONO_BINDING_CONVERSATION_RESET_ENABLED")?.as_deref(),
            false,
        )
        .ok_or("CHRONO_BINDING_CONVERSATION_RESET_ENABLED must be true or false")?;
        let base = lookup("CHRONO_CMAEG_BASE_URL")?;
        let public = lookup("CHRONO_CMAEG_PUBLIC_URL")?;
        let configured_public_api = lookup("CHRONO_CMAEG_PUBLIC_API_URL")?;
        let public_api = nonempty_setting(configured_public_api.as_deref());
        let public_api_aliases = parse_public_api_aliases(
            &lookup("CHRONO_CMAEG_PUBLIC_API_ALIASES")?.unwrap_or_default(),
        )?;
        match gateway_address_plan(
            base,
            public,
            public_api.is_some(),
            public_api_aliases.len(),
            binding_preparation_enabled,
            conversation_reset_enabled,
        ) {
            GatewayAddressPlan::Disabled => Ok(None),
            GatewayAddressPlan::Configured {
                base: base_url,
                public: public_url,
            } => {
                for (key, value) in [
                    ("CHRONO_CMAEG_BASE_URL", &base_url),
                    ("CHRONO_CMAEG_PUBLIC_URL", &public_url),
                ] {
                    super::config_validation::validate_origin(key, value)?;
                }
                let public_api_url = match public_api {
                    Some(value) => validate_public_api_url(value)?,
                    // The index is either the end of the string or an ASCII slash.
                    None => public_url[..gateway_origin_end(public_url.as_bytes())].to_owned(),
                };
                Ok(Some(Self {
                    base_url,
                    public_url,
                    public_api_url,
                    public_api_aliases,
                    binding_preparation_enabled,
                    conversation_reset_enabled,
                }))
            }
            GatewayAddressPlan::Refused => Err(
                "CHRONO_CMAEG_BASE_URL and CHRONO_CMAEG_PUBLIC_URL must be configured together"
                    .into(),
            ),
        }
    }
}

// formal: core — Preserve all alias fields and enforce the proved alias count before URL validation. | process_config_decision::gateway_alias_count_valid
fn parse_public_api_aliases(value: &str) -> Result<Vec<String>, String> {
    let Some(value) = nonempty_setting(Some(value)) else {
        return Ok(vec![]);
    };
    let values = config_comma_fields(value);
    if !crate::process_config_decision::gateway_alias_count_valid(values.len()) {
        return Err("CHRONO_CMAEG_PUBLIC_API_ALIASES allows at most eight exact bases".into());
    }
    values.iter().map(|value| validate_public_api_url(value)).collect()
}

// formal: core — Apply the public API base rule to the original URL, canonical form, parsed components and actual host address. | gateway_config_decision::gateway_public_api_base_valid
fn validate_public_api_url(value: &str) -> Result<String, String> {
    let key = "CHRONO_CMAEG_PUBLIC_API_URL";
    let url =
        reqwest::Url::parse(value).map_err(|_| format!("{key} must be a public API base URL"))?;
    let host = match url.host() {
        Some(url::Host::Domain(name)) => Some(GatewayHost::Domain(name)),
        Some(url::Host::Ipv4(ip)) => Some(GatewayHost::V4(ip.to_bits())),
        Some(url::Host::Ipv6(ip)) => Some(GatewayHost::V6(ip.to_bits())),
        None => None,
    };
    if !gateway_public_api_base_valid(
        value.as_bytes(),
        url.as_str().as_bytes(),
        &super::config_validation::endpoint_parts(&url),
        host,
        url.path().as_bytes(),
    ) {
        return Err(format!("{key} must be a canonical HTTPS base with clean path segments and no credentials, query, fragment or trailing slash"));
    }
    Ok(value.to_owned())
}

#[cfg(test)]
mod public_api_tests {
    use super::*;
    #[test]
    fn binding_preparation_writers_are_explicit_and_default_off() {
        for (value, expected) in [(None, false), (Some("false"), false), (Some("true"), true)] {
            let config = GatewayConfig::from_lookup(&mut |key| {
                Ok(match key {
                    "CHRONO_CMAEG_BASE_URL" | "CHRONO_CMAEG_PUBLIC_URL" => {
                        Some("https://gateway.example".into())
                    }
                    "CHRONO_CMAEG_BINDING_PREPARATION_ENABLED" => value.map(str::to_owned),
                    _ => None,
                })
            })
            .unwrap()
            .unwrap();
            assert_eq!(config.binding_preparation_enabled, expected);
        }
        assert!(GatewayConfig::from_lookup(&mut |key| Ok((key
            == "CHRONO_CMAEG_BINDING_PREPARATION_ENABLED")
            .then(|| "true".into())))
        .is_err());
        assert!(GatewayConfig::from_lookup(&mut |key| Ok((key
            == "CHRONO_CMAEG_BINDING_PREPARATION_ENABLED")
            .then(|| "1".into())))
        .is_err());
    }
    #[test]
    fn public_api_base_requires_a_clean_canonical_namespace() {
        for valid in [
            "https://bot.example/event-gateway",
            "https://gateway.example",
            "http://localhost:8090/event-gateway",
        ] {
            assert_eq!(validate_public_api_url(valid).unwrap(), valid);
        }
        for invalid in [
            "https://bot.example/event-gateway/",
            "https://bot.example/a/../event-gateway",
            "https://bot.example//event-gateway",
            "https://bot.example/%2e%2e/event-gateway",
            "https://user@bot.example/event-gateway",
            "https://bot.example/event-gateway?q=1",
            "https://bot.example/event-gateway#fragment",
            "http://bot.example/event-gateway",
        ] {
            assert!(validate_public_api_url(invalid).is_err(), "{invalid}");
        }
    }
}

#[cfg(test)]
mod alias_tests {
    use super::*;

    #[test]
    fn domain_aliases_are_bounded_exact_clean_bases() {
        assert!(parse_public_api_aliases("").unwrap().is_empty());
        assert_eq!(
            parse_public_api_aliases(
                "https://old.example/event-gateway,https://new.example/event-gateway"
            )
            .unwrap()
            .len(),
            2
        );
        for invalid in [
            "https://old.example/event-gateway,",
            "https://old.example/event-gateway,*",
            "https://new.example/path?query=1",
            "http://public.example",
        ] {
            assert!(parse_public_api_aliases(invalid).is_err());
        }
        assert!(parse_public_api_aliases(&["https://old.example"; 9].join(",")).is_err());
    }
}

#[cfg(test)]
mod reset_tests {
    use super::*;
    #[test]
    fn partition_reset_gate_is_default_closed_and_strict() {
        for (value, expected) in [
            (None, Some(false)),
            (Some("false"), Some(false)),
            (Some("true"), Some(true)),
            (Some("1"), None),
            (Some("TRUE"), None),
        ] {
            let result = GatewayConfig::from_lookup(&mut |key| {
                Ok(match key {
                    "CHRONO_CMAEG_BASE_URL" | "CHRONO_CMAEG_PUBLIC_URL" => {
                        Some("https://gateway.example".into())
                    }
                    "CHRONO_BINDING_CONVERSATION_RESET_ENABLED" => value.map(str::to_owned),
                    _ => None,
                })
            });
            match expected {
                Some(expected) => assert_eq!(
                    result.unwrap().unwrap().conversation_reset_enabled,
                    expected
                ),
                None => assert!(result.is_err()),
            }
        }
    }
}
