//! Decide whether the optional provisioning and owner admission settings apply.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("process_admission_decision_spec.rs");

use crate::process_config_decision::{process_token_valid, TokenKind};
use crate::scalar_config_decision::{unsigned_decimal, unsigned_in_range};

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BotFatherPlan {
    Disabled,
    Configure { binding: String, username: String },
    Invalid,
}

// Rule — Treat empty provisioning fields as absent. Configure only an exact binding and username pair.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures bot_father_plan_rule(binding, username, plan)))]
pub fn bot_father_plan(binding: Option<String>, username: Option<String>) -> BotFatherPlan {
    let binding = match binding {
        Some(value) if !value.is_empty() => Some(value),
        _ => None,
    };
    let username = match username {
        Some(value) if !value.is_empty() => Some(value),
        _ => None,
    };
    match (binding, username) {
        (None, None) => BotFatherPlan::Disabled,
        (Some(binding), Some(username)) => {
            let binding_text: &str = &binding;
            let username_text: &str = &username;
            if process_token_valid(TokenKind::BotFatherBinding, binding_text.as_bytes())
                && process_token_valid(TokenKind::TelegramUsername, username_text.as_bytes())
            {
                BotFatherPlan::Configure { binding, username }
            } else {
                BotFatherPlan::Invalid
            }
        }
        _ => BotFatherPlan::Invalid,
    }
}

// Rule — Always validate an explicit owner limit. Use two when enabled with no configured limit.
#[cfg_attr(verus_keep_ghost, verus_spec(limit => ensures public_owner_limit_rule(raw, enabled, limit)))]
pub fn public_owner_limit(raw: Option<&str>, enabled: bool) -> Option<Option<u16>> {
    let value = if let Some(raw) = raw {
        let value = unsigned_decimal(raw.as_bytes(), false)?;
        if !unsigned_in_range(value, 1, u16::MAX as u64) {
            return None;
        }
        value as u16
    } else {
        2
    };
    Some(if enabled { Some(value) } else { None })
}
