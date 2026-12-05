//! Pure Telegram wire interpretation. Transport and custody stay in cmaeg.
mod addressing;
mod bot;
mod entities;
mod webhook;

pub use addressing::{route, route_chat, valid_token};
pub use bot::{parse_bot_identity, positive_id, BotIdentity, Error};
pub use entities::{mentions, TelegramMentions};
pub use webhook::{classify_webhook_response, validate_webhook, WebhookError};
