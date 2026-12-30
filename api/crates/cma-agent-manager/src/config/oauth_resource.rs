//! Preserve the configured audience bytes for exact provider-evidence matching.

use super::config_validation::endpoint_parts;
use crate::process_endpoint_decision::oauth_resource_endpoint_valid;

// formal: blocked — Parse and project the URL before applying the proved endpoint rule. | process_config_boundary::endpoint_settings_require_their_existing_destinations
pub fn parse(value: Option<String>) -> Result<Option<String>, &'static str> {
    value
        .filter(|v| !v.is_empty())
        .map(|v| {
            let u = url::Url::parse(&v).map_err(|_| "Invalid OAuth API resource URL")?;
            if !oauth_resource_endpoint_valid(&endpoint_parts(&u)) {
                return Err("Invalid OAuth API resource URL");
            }
            Ok(v)
        })
        .transpose()
}
