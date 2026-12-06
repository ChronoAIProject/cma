//! Read authenticated channel evidence; pure validation lives in the Discord leaf.
use super::{discovery::DiscordApi, normalize::snowflake, GatewayError};
use cmaeg_core::channel::Secret;
use serde_json::Value;

pub(super) use cmaeg_discord::discord::thread::ChannelEvidence;

impl DiscordApi {
    pub(super) async fn channel_evidence(
        &self,
        token: &Secret,
        dispatch: &Value,
    ) -> ChannelEvidence {
        self.read_channel_evidence(token, dispatch)
            .await
            .unwrap_or(ChannelEvidence::Unavailable)
    }

    async fn read_channel_evidence(
        &self,
        token: &Secret,
        dispatch: &Value,
    ) -> Result<ChannelEvidence, GatewayError> {
        let channel = snowflake(&dispatch["channel_id"])?;
        // The Gateway MESSAGE_CREATE.thread describes a thread started from
        // the message, not the channel containing it. Never use it here.
        let value: Value = self.get(&format!("channels/{channel}"), token).await?;
        ChannelEvidence::from_channel(&value, dispatch)
    }
}
