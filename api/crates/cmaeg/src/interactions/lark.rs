//! Lark JSON 2.0 cards. Controls contain only a record/revision/action locator;
//! their values are resolved from CMA's encrypted record, never from the click.
use super::{card::decode, Card, Error, InteractionStore};
use crate::channels::resolver::ResolvedChannel;
use cmaeg_core::{
    activity::ConversationKind,
    channel::Platform,
    message::{Block, OutboundMessage, RenderingReport},
};
use serde_json::Value;

pub(crate) fn supported(platform: Platform) -> bool {
    matches!(platform, Platform::Lark | Platform::Feishu)
}

pub(crate) fn requested(message: &OutboundMessage) -> bool {
    super::has_controls(message)
        || message
            .blocks
            .iter()
            .any(|block| matches!(block, Block::Card { .. }))
}

pub(crate) fn capabilities() -> crate::tools::Capabilities {
    crate::tools::Capabilities {
        buttons: "native_card".into(),
        cards: "native_card".into(),
        edit: true,
        ..crate::tools::Capabilities::plain_text()
    }
}

pub(crate) fn project(
    capabilities: &mut crate::tools::Capabilities,
    activity: &cmaeg_core::activity::Activity,
    event: &cmaeg_core::seal::EventRefPayload,
    verified: bool,
    enabled: bool,
) {
    use cmaeg_core::activity::{ActivityKind, ActorKind, SourceKind};
    if !verified
        || event.lineage.is_some()
        || activity.actor.kind != ActorKind::Human
        || activity.conversation.thread_id.is_some()
        || activity.thread.is_some()
        || !matches!(activity.source, SourceKind::NyxidRelay { platform, .. } if supported(platform))
    {
        return;
    }
    // An already issued card remains editable after operators stop new cards.
    if matches!(activity.kind, ActivityKind::Interaction(_)) {
        capabilities.edit = true;
    }
    if enabled {
        capabilities.buttons = "native_card".into();
        capabilities.cards = "native_card".into();
        capabilities.edit = true;
    }
}

pub(crate) fn render(
    message: &OutboundMessage,
    id: &str,
    revision: u64,
) -> Result<(Value, RenderingReport), Error> {
    cmaeg_lark::native_lark::controls::render(message, id, revision).map_err(|_| Error::Denied)
}

pub(crate) fn render_form(
    message: &OutboundMessage,
    id: &str,
    revision: u64,
) -> Result<(Value, RenderingReport), Error> {
    cmaeg_lark::native_lark::controls::render_form(message, id, revision).map_err(|_| Error::Denied)
}

pub(super) fn markup(card: &Card) -> Result<Value, Error> {
    cmaeg_lark::native_lark::controls::render_with_forms(
        &card.message,
        &card.id,
        card.revision,
        card.lark
            .as_ref()
            .is_some_and(|identity| identity.form.is_some()),
    )
    .map(|(markup, _)| markup)
    .map_err(|_| Error::Denied)
}

impl InteractionStore {
    /// Lark does not normally include chat_type in card callbacks. Recover it
    /// only from a bound, current card before applying today's source ACL.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn lark_context(
        &self,
        channel: &ResolvedChannel,
        platform: Platform,
        route: &str,
        actor: &str,
        chat: &str,
        message: &str,
        data: &str,
    ) -> Result<ConversationKind, Error> {
        let (id, _, revision) = decode(data)?;
        let (card, _) = self.load(&id).await?;
        let lark = card.lark.as_ref().ok_or(Error::Denied)?;
        if !supported(platform)
            || lark.platform != platform
            || data.starts_with("clf1:") != lark.form.is_some()
            || revision != Some(card.revision)
            || card.channel_id != channel.id
            || card.route_id != route
            || card.actor != actor
            || card.chat != chat
            || card.thread.is_some()
            || card.superseded
            || card.reference.is_none()
            || card
                .destination
                .as_ref()
                .is_none_or(|d| d.platform_id != message)
        {
            return Err(Error::Denied);
        }
        Ok(lark.conversation)
    }
}
