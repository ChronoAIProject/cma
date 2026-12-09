//! Authenticated channel metadata and persisted thread identity checks.
use super::{facts::snowflake, GatewayError};
use cmaeg_core::activity::{Activity, ActivityConversation, ConversationKind};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Deserialize, Serialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum ChannelEvidence {
    Verified {
        channel_id: String,
        channel_type: u8,
        guild_id: Option<String>,
        parent_id: Option<String>,
    },
    Unavailable,
}

impl ChannelEvidence {
    /// Parse authenticated channel metadata and bind it to the original dispatch.
    pub fn from_channel(value: &Value, dispatch: &Value) -> Result<Self, GatewayError> {
        let channel_id = snowflake(&value["id"])?.to_owned();
        let channel_type = value["type"]
            .as_u64()
            .and_then(|value| u8::try_from(value).ok())
            .ok_or(GatewayError::Protocol)?;
        let optional_id = |name| -> Result<Option<String>, GatewayError> {
            match value.get(name) {
                None | Some(Value::Null) => Ok(None),
                Some(value) => Ok(Some(snowflake(value)?.to_owned())),
            }
        };
        let evidence = Self::Verified {
            channel_id,
            channel_type,
            guild_id: optional_id("guild_id")?,
            parent_id: optional_id("parent_id")?,
        };
        evidence.thread_id(dispatch)?;
        Ok(evidence)
    }

    /// Revalidate persisted evidence against the original dispatch on every
    /// reader path. None means a proven ordinary channel, never missing proof.
    fn thread_id<'a>(&'a self, dispatch: &Value) -> Result<Option<&'a str>, GatewayError> {
        let Self::Verified {
            channel_id,
            channel_type,
            guild_id,
            parent_id,
        } = self
        else {
            return Err(GatewayError::Unavailable);
        };
        let valid = cmaeg_core::channel::valid_discord_id;
        if !valid(channel_id)
            || dispatch["channel_id"].as_str() != Some(channel_id)
            || guild_id.as_deref() != dispatch.get("guild_id").and_then(Value::as_str)
            || guild_id.as_deref().is_some_and(|id| !valid(id))
            || parent_id
                .as_deref()
                .is_some_and(|id| !valid(id) || id == channel_id)
        {
            return Err(GatewayError::Authority);
        }
        match channel_type {
            10..=12 if guild_id.is_some() && parent_id.is_some() => Ok(Some(channel_id)),
            0 | 2 | 5 | 13 if guild_id.is_some() => Ok(None),
            1 | 3 if guild_id.is_none() && parent_id.is_none() => Ok(None),
            _ => Err(GatewayError::Protocol),
        }
    }

    pub fn apply(&self, dispatch: &Value, activity: &mut Activity) -> bool {
        if let Self::Verified { channel_type, .. } = self {
            // Do not grant thread partitioning with admission evaluated against
            // private-message facts when the authenticated channel is a group.
            let expected = if *channel_type == 1 {
                ConversationKind::Private
            } else {
                ConversationKind::Group
            };
            if activity.conversation.kind != expected {
                return false;
            }
        }
        match self.thread_id(dispatch) {
            Ok(thread) => {
                activity.conversation.thread_id = thread.map(str::to_owned);
                true
            }
            Err(_) => false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThreadIdentity {
    channel_id: String,
    channel_type: u8,
    guild_id: String,
    parent_id: String,
}
impl ThreadIdentity {
    pub fn channel_id(&self) -> &str {
        &self.channel_id
    }

    pub fn from_channel(value: &Value) -> Option<Self> {
        let result = Self {
            channel_id: value["id"].as_str()?.into(),
            channel_type: u8::try_from(value["type"].as_u64()?).ok()?,
            guild_id: value["guild_id"].as_str()?.into(),
            parent_id: value["parent_id"].as_str()?.into(),
        };
        result.valid().then_some(result)
    }
    fn valid(&self) -> bool {
        matches!(self.channel_type, 10..=12)
            && [&self.channel_id, &self.guild_id, &self.parent_id]
                .into_iter()
                .all(|id| cmaeg_core::channel::valid_discord_id(id))
            && self.parent_id != self.channel_id
    }
    pub fn matches(&self, conversation: &ActivityConversation) -> bool {
        self.valid()
            && conversation.kind == ConversationKind::Group
            && conversation.id == self.channel_id
            && conversation.thread_id.as_ref() == Some(&self.channel_id)
    }
    pub fn optional_matches(thread: Option<&Self>, conversation: &ActivityConversation) -> bool {
        match thread {
            Some(thread) => thread.matches(conversation),
            None => conversation.thread_id.is_none(),
        }
    }
    pub fn matches_callback(&self, raw: &Value) -> bool {
        raw["channel_id"].as_str() == Some(&self.channel_id)
            && raw["guild_id"].as_str() == Some(&self.guild_id)
            && raw
                .pointer("/channel/type")
                .is_none_or(|kind| kind.as_u64() == Some(u64::from(self.channel_type)))
            && raw
                .pointer("/channel/guild_id")
                .is_none_or(|id| id.as_str() == Some(&self.guild_id))
            && raw
                .pointer("/channel/parent_id")
                .is_none_or(|id| id.as_str() == Some(&self.parent_id))
    }
}
