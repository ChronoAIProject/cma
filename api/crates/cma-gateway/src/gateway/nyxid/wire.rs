//! Decode NyxID responses before projecting the fields used by Gateway rules.
use crate::rules::provider_observation::{ChannelBot, Route};
use serde::Deserialize;

#[derive(Deserialize)]
pub(super) struct ChannelBotWire {
    id: String,
    user_id: String,
    platform: String,
    platform_bot_username: String,
    is_active: bool,
}

impl ChannelBotWire {
    // formal: no decision — Carry each provider Bot field into its corresponding observation.
    pub(super) fn into_observation(self) -> ChannelBot {
        ChannelBot {
            id: self.id,
            user_id: self.user_id,
            platform: self.platform,
            platform_bot_username: self.platform_bot_username,
            is_active: self.is_active,
        }
    }
}

#[derive(Deserialize)]
pub(super) struct Routes {
    pub(super) conversations: Vec<RouteWire>,
    pub(super) total: u64,
}

#[derive(Deserialize)]
pub(super) struct RouteWire {
    pub(super) id: String,
    channel_bot_id: Option<String>,
    platform: String,
    agent_api_key_id: String,
    platform_conversation_id: String,
    default_agent: bool,
    is_active: bool,
}

impl RouteWire {
    // formal: no decision — Carry each provider route field into its corresponding observation.
    pub(super) fn into_observation(self) -> Route {
        Route {
            id: self.id,
            channel_bot_id: self.channel_bot_id,
            platform: self.platform,
            agent_api_key_id: self.agent_api_key_id,
            platform_conversation_id: self.platform_conversation_id,
            default_agent: self.default_agent,
            is_active: self.is_active,
        }
    }
}
