//! Preserve the configured audience bytes for exact provider-evidence matching.

use super::config_validation::endpoint_parts;
use crate::domain_config_decision::nonempty_setting;
use crate::process_endpoint_decision::oauth_resource_endpoint_valid;

// formal: core — Validate the parsed nonempty OAuth endpoint and retain the exact configured spelling. | process_endpoint_decision::oauth_resource_endpoint_valid
pub fn parse(value: Option<String>) -> Result<Option<String>, &'static str> {
    let Some(raw) = nonempty_setting(value.as_deref()) else {
        return Ok(None);
    };
    let url = url::Url::parse(raw).map_err(|_| "Invalid OAuth API resource URL")?;
    if !oauth_resource_endpoint_valid(&endpoint_parts(&url)) {
        return Err("Invalid OAuth API resource URL");
    }
    Ok(value)
}
