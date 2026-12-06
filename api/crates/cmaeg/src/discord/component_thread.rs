//! Authenticated existing-thread identity retained with component authority.
use super::{DiscordApi, GatewayError};
use crate::{
    channels::resolver::ResolvedChannel,
    interactions::{Error, InteractionStore},
};
use cmaeg_core::activity::Activity;
use serde_json::Value;

pub use cmaeg_discord::discord::thread::ThreadIdentity;

impl DiscordApi {
    /// Existing consumed cards may finish a lost inbox write after the original
    /// deadline. Final consumption still requires the exact prior click. Fresh
    /// clicks authenticate current metadata within the original ACK budget.
    pub(super) async fn component_thread(
        &self,
        channel: &ResolvedChannel,
        store: &InteractionStore,
        activity: &mut Activity,
        raw: &Value,
        deadline: tokio::time::Instant,
    ) -> Result<Option<ThreadIdentity>, Error> {
        let custom = raw["data"]["custom_id"].as_str().ok_or(Error::Denied)?;
        let (thread, consumed) = store.discord_thread(custom).await?;
        let Some(thread) = thread else {
            return if matches!(
                raw.pointer("/channel/type").and_then(Value::as_u64),
                Some(10..=12)
            ) {
                Err(Error::Denied)
            } else {
                Ok(None)
            };
        };
        if !thread.matches_callback(raw) {
            return Err(Error::Denied);
        }
        if !consumed {
            if tokio::time::Instant::now() >= deadline {
                return Err(Error::Denied);
            }
            let cmaeg_core::activity::SourceKind::Discord { bot_id } = &activity.source else {
                return Err(Error::Denied);
            };
            let token = super::rest::token(channel, bot_id).ok_or(Error::Denied)?;
            let current: Value = tokio::time::timeout_at(
                deadline,
                self.get(&format!("channels/{}", thread.channel_id()), token),
            )
            .await
            .map_err(|_| Error::Denied)?
            .map_err(|error| match error {
                GatewayError::Unavailable | GatewayError::RateLimited => Error::Unavailable,
                _ => Error::Denied,
            })?;
            if ThreadIdentity::from_channel(&current).as_ref() != Some(&thread) {
                return Err(Error::Denied);
            }
        }
        activity.conversation.thread_id = Some(thread.channel_id().to_owned());
        if !thread.matches(&activity.conversation) {
            return Err(Error::Denied);
        }
        Ok(Some(thread))
    }
}
