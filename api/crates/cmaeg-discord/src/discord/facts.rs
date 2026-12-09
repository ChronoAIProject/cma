//! Strict mention, reply and sender facts shared by native and relay ingress.
use super::{protocol::snowflake as numeric_id, GatewayError};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactError {
    Invalid,
    Identity,
}
const INVALID: FactError = FactError::Invalid;
const IDENTITY: FactError = FactError::Identity;

pub fn bool_fact(object: &Value, field: &str) -> Result<bool, FactError> {
    match object.get(field) {
        None => Ok(false),
        Some(Value::Bool(value)) => Ok(*value),
        _ => Err(INVALID),
    }
}

pub fn mentions(message: &Value, bot: Option<&str>) -> Result<Option<bool>, FactError> {
    let mentions = match message.get("mentions") {
        None => &[][..],
        Some(Value::Array(values)) => values.as_slice(),
        _ => return Err(INVALID),
    };
    Ok(bot.map(|bot| {
        mentions
            .iter()
            .any(|user| numeric_id(&user["id"]) == Some(bot))
    }))
}

pub fn reply_author(
    message: &Value,
    parent: &str,
    chat: &str,
    bot: Option<&str>,
) -> Result<Option<bool>, FactError> {
    let Some(reply) = message.get("referenced_message").filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    if numeric_id(&reply["id"]) != Some(parent)
        || reply["channel_id"].as_str().is_some_and(|id| id != chat)
        || message["message_reference"]["channel_id"]
            .as_str()
            .is_some_and(|id| id != chat)
    {
        return Err(IDENTITY);
    }
    let author = numeric_id(&reply["author"]["id"]).ok_or(INVALID)?;
    Ok(bot.map(|id| id == author))
}

/// Native message identities use the core's canonical Discord snowflake rules.
pub fn snowflake(value: &Value) -> Result<&str, GatewayError> {
    value
        .as_str()
        .filter(|id| cmaeg_core::channel::valid_discord_id(id))
        .ok_or(GatewayError::Protocol)
}
