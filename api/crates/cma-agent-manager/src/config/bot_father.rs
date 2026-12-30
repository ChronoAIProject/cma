//! Explicit opt-in for an actor-authorized provisioning integration.

use crate::process_admission_decision::{bot_father_plan, BotFatherPlan};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotFatherConfig {
    pub binding_id: String,
    pub username: String,
}
impl BotFatherConfig {
    // formal: core — Read both settings and apply the proved provisioning pair without changing either value. | process_admission_decision::bot_father_plan
    pub fn from_lookup(
        lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
    ) -> Result<Option<Self>, String> {
        let binding = lookup("CHRONO_BOT_FATHER_BINDING_ID")?;
        let username = lookup("CHRONO_BOT_FATHER_TELEGRAM_USERNAME")?;
        match bot_father_plan(binding, username) {
            BotFatherPlan::Disabled => Ok(None),
            BotFatherPlan::Configure { binding, username } => Ok(Some(Self {
                binding_id: binding,
                username,
            })),
            BotFatherPlan::Invalid => {
                Err("Bot Father requires both a valid binding ID and Telegram username".into())
            }
        }
    }
}
