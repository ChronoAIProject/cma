//! Optional NyxID prepaid Sandbox funding configuration.

use super::config_validation::endpoint_parts;
use crate::billing_config_decision::{
    funding_credentials, funding_emitter_conflicts, funding_producer_id, FundingCredentialPlan,
};
use crate::gateway_config_decision::gateway_origin_end;
use crate::process_endpoint_decision::https_endpoint_valid;
use crate::scalar_config_decision::required_value;

use crate::process_config_decision::{process_token_valid, TokenKind};

#[derive(Clone, Debug)]
pub struct SandboxBillingConfig {
    pub base_url: reqwest::Url,
    /// The environment variable name containing the credential. The secret is
    /// resolved only at request time and is never retained in configuration.
    pub credential_ref: String,
    /// Environment reference names only; credential values never enter Config.
    pub client_credentials: Option<(String, String)>,
    pub producer_id: String,
}

impl SandboxBillingConfig {
    // formal: core — Apply the single-emitter, credential-plan and producer identity rules to the settings in their original order. | billing_config_decision::funding_credentials
    pub fn from_lookup(
        lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
    ) -> Result<Option<Self>, String> {
        if !crate::feature_validation::strict_switch(
            lookup("CHRONO_NYXID_SANDBOX_BILLING_ENABLED")?.as_deref(),
            false,
        )
        .ok_or("CHRONO_NYXID_SANDBOX_BILLING_ENABLED must be true or false")?
        {
            return Ok(None);
        }
        if funding_emitter_conflicts(lookup("CHRONO_USAGE_BILLING_ENABLED")?.as_deref()) {
            return Err(
                "NyxID funding requires CHRONO_USAGE_BILLING_ENABLED=false (single emitter)".into(),
            );
        }
        let base =
            super::config_validation::required(lookup, "CHRONO_NYXID_SANDBOX_BILLING_BASE_URL")?;
        let end = gateway_origin_end(base.as_bytes());
        let base_url =
            reqwest::Url::parse(&format!("{}/", &base[..end])).map_err(|_| {
                "CHRONO_NYXID_SANDBOX_BILLING_BASE_URL must be an HTTPS URL".to_string()
            })?;
        if !https_endpoint_valid(&endpoint_parts(&base_url)) {
            return Err("CHRONO_NYXID_SANDBOX_BILLING_BASE_URL must be an HTTPS URL without credentials or query parameters".into());
        }
        let id_key = "CHRONO_NYXID_SANDBOX_BILLING_CLIENT_ID_REF";
        let secret_key = "CHRONO_NYXID_SANDBOX_BILLING_CLIENT_SECRET_REF";
        let id = lookup(id_key)?;
        let secret = lookup(secret_key)?;
        let client_credentials = match funding_credentials(id, secret) {
            FundingCredentialPlan::Reference => None,
            FundingCredentialPlan::ClientCredentials { id, secret } => {
                for (key, reference) in [(id_key, &id), (secret_key, &secret)] {
                    validate_reference(key, reference)?;
                    let value = lookup(reference).map_err(|_| {
                        format!("{key} references an unavailable environment value")
                    })?;
                    if required_value(value).is_none() {
                        return Err(format!(
                            "{key} must reference a present, nonempty environment value"
                        ));
                    }
                }
                Some((id, secret))
            }
            FundingCredentialPlan::Incomplete => {
                return Err(format!("{id_key} and {secret_key} must both be set"));
            }
        };
        let credential_ref = if client_credentials.is_none() {
            let key = "CHRONO_NYXID_SANDBOX_BILLING_CREDENTIAL_REF";
            let reference = super::config_validation::required(lookup, key)?;
            validate_reference(key, &reference)?;
            reference
        } else {
            String::new()
        };
        let producer_id =
            super::config_validation::required(lookup, "CHRONO_NYXID_SANDBOX_BILLING_PRODUCER_ID")?;
        if !uuid::Uuid::parse_str(&producer_id).is_ok_and(|id| {
            funding_producer_id(&producer_id, &id.to_string(), id.get_version_num())
        }) {
            return Err("CHRONO_NYXID_SANDBOX_BILLING_PRODUCER_ID is invalid".into());
        }
        Ok(Some(Self {
            base_url,
            credential_ref,
            client_credentials,
            producer_id,
        }))
    }
}

// formal: core — Apply the proved reference grammar and attach the setting-specific error. | process_config_decision::process_token_valid
fn validate_reference(key: &str, value: &str) -> Result<(), String> {
    if !process_token_valid(TokenKind::CredentialReference, value.as_bytes()) {
        return Err(format!(
            "{key} must name an environment or secret reference"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lookup(key: &str) -> Option<String> {
        Some(
            match key {
                "CHRONO_NYXID_SANDBOX_BILLING_ENABLED" => "true",
                "CHRONO_NYXID_SANDBOX_BILLING_BASE_URL" => {
                    "https://nyx.example/api/v1/billing/sandboxes"
                }
                "CHRONO_NYXID_SANDBOX_BILLING_CREDENTIAL_REF" => "NYXID_PRODUCER_TOKEN",
                "CHRONO_NYXID_SANDBOX_BILLING_PRODUCER_ID" => {
                    "6e660487-dba4-4be9-ae06-4593b41c4a30"
                }
                _ => return None,
            }
            .into(),
        )
    }

    #[test]
    fn disabled_is_default() {
        assert!(SandboxBillingConfig::from_lookup(&mut |_| Ok(None))
            .unwrap()
            .is_none());
    }

    #[test]
    fn enabled_requires_reference_only() {
        let config = SandboxBillingConfig::from_lookup(&mut |key| Ok(lookup(key))).unwrap();
        assert_eq!(config.unwrap().credential_ref, "NYXID_PRODUCER_TOKEN");
    }
}

#[cfg(test)]
mod validation_tests {
    use super::*;
    fn valid(key: &str) -> Option<String> {
        Some(
            match key {
                "CHRONO_NYXID_SANDBOX_BILLING_ENABLED" => "true",
                "CHRONO_NYXID_SANDBOX_BILLING_BASE_URL" => {
                    "https://nyx.example/api/v1/billing/sandboxes"
                }
                "CHRONO_NYXID_SANDBOX_BILLING_CREDENTIAL_REF" => "NYXID_TOKEN",
                "CHRONO_NYXID_SANDBOX_BILLING_PRODUCER_ID" => {
                    "6e660487-dba4-4be9-ae06-4593b41c4a30"
                }
                _ => return None,
            }
            .into(),
        )
    }
    #[test]
    fn validates_configuration_without_reading_secrets_or_allowing_two_emitters() {
        for (key, value) in [
            ("CHRONO_NYXID_SANDBOX_BILLING_ENABLED", "yes"),
            ("CHRONO_USAGE_BILLING_ENABLED", "true"),
            (
                "CHRONO_NYXID_SANDBOX_BILLING_BASE_URL",
                "http://example.com",
            ),
            (
                "CHRONO_NYXID_SANDBOX_BILLING_BASE_URL",
                "https://user:secret@example.com",
            ),
            (
                "CHRONO_NYXID_SANDBOX_BILLING_BASE_URL",
                "https://example.com?token=secret",
            ),
            (
                "CHRONO_NYXID_SANDBOX_BILLING_BASE_URL",
                "https://example.com#secret",
            ),
            ("CHRONO_NYXID_SANDBOX_BILLING_BASE_URL", "invalid"),
            (
                "CHRONO_NYXID_SANDBOX_BILLING_CREDENTIAL_REF",
                "secret/value",
            ),
            ("CHRONO_NYXID_SANDBOX_BILLING_PRODUCER_ID", "not-uuid"),
        ] {
            assert!(
                SandboxBillingConfig::from_lookup(&mut |name| Ok(if name == key {
                    Some(value.into())
                } else {
                    valid(name)
                }))
                .is_err(),
                "{key}"
            );
        }
        for key in [
            "CHRONO_NYXID_SANDBOX_BILLING_BASE_URL",
            "CHRONO_NYXID_SANDBOX_BILLING_CREDENTIAL_REF",
            "CHRONO_NYXID_SANDBOX_BILLING_PRODUCER_ID",
        ] {
            assert!(
                SandboxBillingConfig::from_lookup(&mut |name| Ok(if name == key {
                    None
                } else {
                    valid(name)
                }))
                .is_err()
            );
        }
        assert!(SandboxBillingConfig::from_lookup(&mut |key| {
            assert_eq!(key, "CHRONO_NYXID_SANDBOX_BILLING_ENABLED");
            Ok(Some("false".into()))
        })
        .unwrap()
        .is_none());
    }
}

#[cfg(test)]
mod credentials_tests {
    use super::*;
    const ID: &str = "CHRONO_NYXID_SANDBOX_BILLING_CLIENT_ID_REF";
    const SECRET: &str = "CHRONO_NYXID_SANDBOX_BILLING_CLIENT_SECRET_REF";
    fn configured(key: &str) -> Option<String> {
        Some(
            match key {
                "CHRONO_NYXID_SANDBOX_BILLING_ENABLED" => "true",
                "CHRONO_NYXID_SANDBOX_BILLING_BASE_URL" => {
                    "https://nyx.example/api/v1/billing/sandboxes/"
                }
                "CHRONO_NYXID_SANDBOX_BILLING_PRODUCER_ID" => {
                    "6e660487-dba4-4be9-ae06-4593b41c4a30"
                }
                ID => "NYXID_CMA_BILLING_PRODUCER_CLIENT_ID",
                SECRET => "NYXID_CMA_BILLING_PRODUCER_CLIENT_SECRET",
                "NYXID_CMA_BILLING_PRODUCER_CLIENT_ID" => "test id",
                "NYXID_CMA_BILLING_PRODUCER_CLIENT_SECRET" => "test secret",
                _ => return None,
            }
            .into(),
        )
    }
    #[test]
    fn paired_refs_select_oauth_without_requiring_static_credentials() {
        let config = SandboxBillingConfig::from_lookup(&mut |key| Ok(configured(key)))
            .unwrap()
            .unwrap();
        assert!(config.credential_ref.is_empty());
        assert_eq!(
            config.client_credentials,
            Some((
                "NYXID_CMA_BILLING_PRODUCER_CLIENT_ID".into(),
                "NYXID_CMA_BILLING_PRODUCER_CLIENT_SECRET".into()
            ))
        );
        assert!(!format!("{config:?}").contains("test secret"));
    }
    #[test]
    fn partial_empty_invalid_and_missing_environment_values_are_rejected() {
        for (changed, replacement) in [
            (ID, None),
            (SECRET, None),
            (ID, Some("")),
            (SECRET, Some("")),
            (ID, Some("invalid ref")),
            (SECRET, Some(" ")),
            ("NYXID_CMA_BILLING_PRODUCER_CLIENT_ID", None),
            ("NYXID_CMA_BILLING_PRODUCER_CLIENT_SECRET", None),
            ("NYXID_CMA_BILLING_PRODUCER_CLIENT_SECRET", Some("  ")),
        ] {
            let error = SandboxBillingConfig::from_lookup(&mut |key| {
                Ok(if key == changed {
                    replacement.map(str::to_owned)
                } else {
                    configured(key)
                })
            })
            .unwrap_err();
            assert!(error.contains("CLIENT_ID_REF") || error.contains("CLIENT_SECRET_REF"));
            assert!(!error.contains("test secret"));
        }
    }
    #[test]
    fn empty_new_refs_preserve_static_mode_and_do_not_read_its_secret() {
        let config = SandboxBillingConfig::from_lookup(&mut |key| {
            Ok(match key {
                ID | SECRET => Some(String::new()),
                "CHRONO_NYXID_SANDBOX_BILLING_CREDENTIAL_REF" => Some("STATIC_TOKEN".into()),
                "STATIC_TOKEN" => panic!("static token remains resolved at request time"),
                _ => configured(key),
            })
        })
        .unwrap()
        .unwrap();
        assert!(config.client_credentials.is_none());
        assert_eq!(config.credential_ref, "STATIC_TOKEN");
    }
}
