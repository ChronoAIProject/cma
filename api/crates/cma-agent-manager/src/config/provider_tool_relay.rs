//! Explicit provider bindings whose native tool transport may use the CMA relay.

use super::config_validation::endpoint_parts;
use crate::config_token_order::sorted_unique_config_tokens;
use crate::domain_config_decision::nonempty_setting;
use crate::gateway_config_decision::gateway_origin_end;
use crate::process_endpoint_decision::https_endpoint_valid;
use crate::provider_relay_decision::{relay_bindings_valid, relay_endpoints_valid};

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderToolRelay {
    pub bindings: Vec<String>,
    pub from_endpoint: String,
    pub upstream: String,
}

impl ProviderToolRelay {
    // formal: core — Project the stored endpoint and binding list into the proved exact match. | process_config_decision::provider_relay_applies
    pub fn applies(&self, binding: &str, endpoint: &str) -> bool {
        crate::process_config_decision::provider_relay_applies(
            &self.from_endpoint,
            endpoint,
            &self.bindings,
            binding,
        )
    }
}

// formal: blocked — Decode the setting and parse its URL, then apply relay_endpoints_valid, relay_bindings_valid and sorted_unique_config_tokens. | process_config_boundary::gateway_and_relay_keep_exact_route_policies
pub fn parse(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
    public_origin: &str,
) -> Result<Option<ProviderToolRelay>, String> {
    let invalid = || {
        "CHRONO_PROVIDER_TOOL_RELAY requires exact binding IDs and one canonical gateway migration"
            .to_owned()
    };
    let configured = lookup("CHRONO_PROVIDER_TOOL_RELAY")?;
    let Some(raw) = nonempty_setting(configured.as_deref()) else {
        return Ok(None);
    };
    let mut config: ProviderToolRelay = serde_json::from_str(raw).map_err(|_| invalid())?;
    let origin = super::config_validation::parse_canonical_https_origin(
        "CHRONO_PROVIDER_TOOL_RELAY",
        public_origin,
    )?;
    let from = url::Url::parse(&config.from_endpoint).map_err(|_| invalid())?;
    if !https_endpoint_valid(&endpoint_parts(&from))
        || !relay_endpoints_valid(
            &config.from_endpoint,
            from.as_str(),
            &config.upstream,
            &origin.as_bytes()[..gateway_origin_end(origin.as_bytes())],
        )
        || !relay_bindings_valid(&config.bindings)
    {
        return Err(invalid());
    }
    let bindings: Vec<_> = config.bindings.iter().map(String::as_str).collect();
    config.bindings = sorted_unique_config_tokens(&bindings)
        .into_iter()
        .map(str::to_owned)
        .collect();
    Ok(Some(config))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn relay_is_explicit_and_cannot_forward_to_an_arbitrary_destination() {
        assert!(parse(&mut |_| Ok(None), "https://cma.example")
            .unwrap()
            .is_none());
        let value = serde_json::json!({"bindings":["bnd_0123456789abcdef0123456789abcdef"],"from_endpoint":"https://old.example/mcp","upstream":"https://cma.example/event-gateway/mcp"});
        assert!(
            parse(&mut |_| Ok(Some(value.to_string())), "https://cma.example")
                .unwrap()
                .is_some()
        );
        for upstream in [
            "https://evil.example/mcp",
            "https://cma.example/api/v1/admin",
            "http://cma.example/event-gateway/mcp",
        ] {
            let mut invalid = value.clone();
            invalid["upstream"] = upstream.into();
            assert!(parse(
                &mut |_| Ok(Some(invalid.to_string())),
                "https://cma.example"
            )
            .is_err());
        }
        for binding in ["*", "bnd_short", "bnd_0123456789abcdef0123456789abcdeg"] {
            let mut invalid = value.clone();
            invalid["bindings"] = serde_json::json!([binding]);
            assert!(parse(
                &mut |_| Ok(Some(invalid.to_string())),
                "https://cma.example"
            )
            .is_err());
        }
    }
}
