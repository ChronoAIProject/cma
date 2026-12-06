//! Compatibility boundary for native and authenticated relay Discord facts.
use crate::ingress::relay::VerificationError;
use cmaeg_discord::discord::facts::{self, FactError};
use serde_json::Value;

fn verification_error(error: FactError) -> VerificationError {
    VerificationError(match error {
        FactError::Invalid => "discord_event_invalid",
        FactError::Identity => "discord_identity_mismatch",
    })
}
pub(crate) fn bool_fact(object: &Value, field: &str) -> Result<bool, VerificationError> {
    facts::bool_fact(object, field).map_err(verification_error)
}
pub(crate) fn mentions(
    message: &Value,
    bot: Option<&str>,
) -> Result<Option<bool>, VerificationError> {
    facts::mentions(message, bot).map_err(verification_error)
}
pub(crate) fn reply_author(
    message: &Value,
    parent: &str,
    chat: &str,
    bot: Option<&str>,
) -> Result<Option<bool>, VerificationError> {
    facts::reply_author(message, parent, chat, bot).map_err(verification_error)
}
