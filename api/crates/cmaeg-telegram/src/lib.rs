//! Pure Telegram wire interpretation. Transport and custody stay in cmaeg.
mod addressing;
pub mod album;
mod bot;
mod entities;
pub mod files;
pub mod media;
mod media_kind;
pub mod message;
pub mod presentation;
mod response;
pub mod topics;
mod webhook;

pub use addressing::{route, route_chat, valid_token};
pub use bot::{parse_bot_identity, positive_id, BotIdentity, Error};
pub use entities::{mentions, TelegramMentions};
pub use media_kind::MediaKind;
pub use response::{classify_response, ResponseKind};
pub use webhook::{classify_webhook_response, validate_webhook, WebhookError};
