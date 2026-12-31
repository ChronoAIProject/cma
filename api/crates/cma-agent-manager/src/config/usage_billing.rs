//! Optional export to the billing provider already used by NyxID.

use super::config_validation::endpoint_parts;
use crate::billing_config_decision::usage_api_path_valid;
use crate::gateway_config_decision::gateway_origin_end;
use crate::process_endpoint_decision::https_endpoint_valid;

use crate::process_config_decision::{process_token_valid, TokenKind};

#[derive(Clone)]
pub struct UsageBillingConfig {
    pub api_url: reqwest::Url,
    pub api_key: zeroize::Zeroizing<String>,
    pub plan_code: String,
}

impl UsageBillingConfig {
    // formal: core — Validate the configured provider endpoint and plan before reading the secret. | billing_config_decision::usage_api_path_valid
    pub fn from_lookup(
        lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
    ) -> Result<Option<Self>, String> {
        if !crate::feature_validation::strict_switch(
            lookup("CHRONO_USAGE_BILLING_ENABLED")?.as_deref(),
            false,
        )
        .ok_or("CHRONO_USAGE_BILLING_ENABLED must be true or false")?
        {
            return Ok(None);
        }
        let base = super::config_validation::required(lookup, "CHRONO_USAGE_LAGO_API_URL")?;
        let end = gateway_origin_end(base.as_bytes());
        let api_url =
            reqwest::Url::parse(&format!("{}/", &base[..end])).map_err(|_| {
                "CHRONO_USAGE_LAGO_API_URL must be the complete HTTPS API base ending /api/v1"
                    .to_string()
            })?;
        if !https_endpoint_valid(&endpoint_parts(&api_url))
            || !usage_api_path_valid(api_url.path().as_bytes())
        {
            return Err(
                "CHRONO_USAGE_LAGO_API_URL must be the complete HTTPS API base ending /api/v1"
                    .into(),
            );
        }
        let plan_code = super::config_validation::required(lookup, "CHRONO_USAGE_LAGO_PLAN_CODE")?;
        if !process_token_valid(TokenKind::UsagePlan, plan_code.as_bytes()) {
            return Err("CHRONO_USAGE_LAGO_PLAN_CODE must be a provider plan code".into());
        }
        Ok(Some(Self {
            api_url,
            api_key: super::config_validation::required(lookup, "CHRONO_USAGE_LAGO_API_KEY")?
                .into(),
            plan_code,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn enabled_delivery_requires_an_explicit_https_provider_target_and_secret() {
        assert!(UsageBillingConfig::from_lookup(&mut |_| Ok(None))
            .unwrap()
            .is_none());
        for base in [
            "http://billing.example/api/v1",
            "https://user@billing.example/api/v1",
            "https://billing.example/api/v1?secret=hidden",
            "https://billing.example/",
        ] {
            let result = UsageBillingConfig::from_lookup(&mut |key| {
                Ok(Some(
                    match key {
                        "CHRONO_USAGE_BILLING_ENABLED" => "true",
                        "CHRONO_USAGE_LAGO_API_URL" => base,
                        "CHRONO_USAGE_LAGO_API_KEY" => "fixture-only",
                        "CHRONO_USAGE_LAGO_PLAN_CODE" => "starter",
                        _ => unreachable!(),
                    }
                    .into(),
                ))
            });
            assert!(result.is_err());
        }
        for missing in [
            "CHRONO_USAGE_LAGO_API_URL",
            "CHRONO_USAGE_LAGO_API_KEY",
            "CHRONO_USAGE_LAGO_PLAN_CODE",
        ] {
            assert!(UsageBillingConfig::from_lookup(&mut |key| {
                if key == missing {
                    return Ok(None);
                }
                Ok(Some(
                    match key {
                        "CHRONO_USAGE_BILLING_ENABLED" => "true",
                        "CHRONO_USAGE_LAGO_API_URL" => "https://billing.example/api/api/v1",
                        "CHRONO_USAGE_LAGO_API_KEY" => "fixture-only",
                        "CHRONO_USAGE_LAGO_PLAN_CODE" => "starter",
                        _ => unreachable!(),
                    }
                    .into(),
                ))
            })
            .is_err());
        }
    }
}
