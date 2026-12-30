//! Explicit opt-in for an actor-authorized provisioning integration.

use crate::process_config_decision::{process_token_valid, TokenKind};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotFatherConfig {
    pub binding_id: String,
    pub username: String,
}
impl BotFatherConfig {
    pub fn from_lookup(
        lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
    ) -> Result<Option<Self>, String> {
        let binding = lookup("CHRONO_BOT_FATHER_BINDING_ID")?.filter(|v| !v.is_empty());
        let username = lookup("CHRONO_BOT_FATHER_TELEGRAM_USERNAME")?.filter(|v| !v.is_empty());
        match (binding, username) {
            (None, None) => Ok(None),
            (Some(binding_id), Some(username))
                if process_token_valid(TokenKind::BotFatherBinding, binding_id.as_bytes())
                    && process_token_valid(TokenKind::TelegramUsername, username.as_bytes()) =>
            {
                Ok(Some(Self {
                    binding_id,
                    username,
                }))
            }
            _ => Err("Bot Father requires both a valid binding ID and Telegram username".into()),
        }
    }
}
