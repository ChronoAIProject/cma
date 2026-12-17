//! Baseline capabilities projected for each supported delivery transport.
use super::{Capabilities, ToolsState};
use crate::{auth::AgentCaller, channels::resolver::ResolvedChannel};
use cmaeg_core::channel::Platform;
use cmaeg_core::seal::EventRefPayload;
use cmaeg_tools::context::{self as pure, RelayPlatform, Transport};

impl Capabilities {
    pub(super) fn from_baseline(base: pure::Baseline) -> Self {
        Self {
            edit: base.edit,
            typing: base.typing,
            forms: None,
            buttons: base.buttons.into(),
            cards: base.cards.into(),
            attachments: base.attachments.into(),
            max_text_chars: base.max_text_chars,
            inbound_media: None,
            native_media: None,
            native_media_edits: None,
            whatsapp_templates: None,
            whatsapp_template_components: None,
            message_effects: None,
            thread_history: None,
            topic_lifecycle: None,
            topic_creation: None,
            thread_lifecycle: None,
            native_thread_start: None,
            structured_replies: None,
            reply_with_received_sticker: None,
            conversation_history: None,
        }
    }
    pub fn custom() -> Self {
        Self::from_baseline(pure::baseline(Transport::Custom, false))
    }
    pub fn native_telegram() -> Self {
        Self::from_baseline(pure::baseline(Transport::NativeTelegram, false))
    }
    pub fn telegram() -> Self {
        Self::from_baseline(pure::baseline(Transport::Telegram, false))
    }
    pub fn plain_text() -> Self {
        Self::from_baseline(pure::baseline(Transport::PlainText, false))
    }
    pub fn relay(platform: Platform) -> Self {
        Self::relay_with_text_edits(platform, false)
    }
    pub fn relay_with_text_edits(platform: Platform, enabled: bool) -> Self {
        let platform = match platform {
            Platform::Telegram => RelayPlatform::Telegram,
            Platform::Discord => RelayPlatform::Discord,
            Platform::Lark => RelayPlatform::Lark,
            Platform::Feishu => RelayPlatform::Feishu,
            Platform::Slack | Platform::Whatsapp => RelayPlatform::Other,
        };
        Self::from_baseline(pure::baseline(Transport::Relay(platform), enabled))
    }
}

impl ToolsState {
    pub(in crate::tools) async fn enrich_conversation_capabilities(
        &self,
        caller: AgentCaller,
        event: &EventRefPayload,
        channel: &ResolvedChannel,
        capabilities: &mut Capabilities,
    ) {
        capabilities.structured_replies = self
            .structured_reply_capability(caller, channel, event)
            .await;
        capabilities.reply_with_received_sticker = self
            .received_sticker_capability(caller, channel, event, true)
            .await;
        capabilities.topic_creation = self.topic_creation_capability(caller, event).await;
        capabilities.topic_lifecycle = self.topic_capabilities(caller, event, channel).await;
        capabilities.thread_lifecycle = self.thread_capabilities(caller, event, channel).await;
        capabilities.conversation_history = self.history_capabilities(caller, event, channel).await;
    }
}

#[cfg(test)]
#[path = "context_policy_tests.rs"]
mod policy_tests;
