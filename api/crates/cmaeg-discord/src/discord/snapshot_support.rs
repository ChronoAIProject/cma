use super::GatewayError;
use serde_json::Value;

pub(super) fn snowflake(value: &Value) -> Result<&str, GatewayError> {
    value
        .as_str()
        .filter(|id| cmaeg_core::channel::valid_discord_id(id))
        .ok_or(GatewayError::Protocol)
}
