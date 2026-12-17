//! Lark exposes received sticker keys, but explicitly forbids downloading stickers.
//! The key stays in sealed ingress storage; only this module can send a proved key.
use super::{message::Message, Client, Error};
use crate::{channels::resolver::ResolvedChannel, records::RecordClient};
use cmaeg_core::{
    activity::ActivityKind,
    channel::{lark_resources::safe_id, NativeLarkReply, Secret},
    seal::{EventRefPayload, MasterKeyRing, ReplyAddress},
};
use serde_json::json;
use std::sync::Arc;

pub(crate) use cmaeg_lark::native_lark::stickers::{ReceivedSticker, DESCRIPTION};
/// A sticker proved against original ingress custody and its exact selected target.
/// No public constructor, no caller-provided key or recipient, and no Debug output.
pub(crate) struct RetainedSticker {
    sticker: ReceivedSticker,
    reply: NativeLarkReply,
}
pub(crate) async fn load(
    records: RecordClient,
    keys: Arc<MasterKeyRing>,
    channel: &ResolvedChannel,
    event: &EventRefPayload,
) -> Option<RetainedSticker> {
    let ReplyAddress::NativeLark(reply) = &event.reply else {
        return None;
    };
    let plan = crate::turns::routed::retained_received_source(records, keys, channel, event)
        .await
        .ok()?;
    let Message::Text {
        message_id,
        chat_id,
        sender,
        text,
        resources,
        received_sticker: Some(sticker),
        thread_id,
        created_ms,
        group,
        mentioned,
        ..
    } = serde_json::from_slice(&plan.source_body).ok()?
    else {
        return None;
    };
    let ActivityKind::Message {
        text: public_text,
        attachments,
        ..
    } = &plan.activity.kind
    else {
        return None;
    };
    let occurred = time::OffsetDateTime::from_unix_timestamp_nanos(created_ms as i128 * 1_000_000)
        .ok()?
        .format(&time::format_description::well_known::Rfc3339)
        .ok()?;
    if !safe_id(sticker.file_key(), 1024)
        || !resources.is_empty()
        || text != DESCRIPTION
        || public_text != &text
        || attachments != &[sticker.attachment(&message_id)]
        || message_id != reply.message_id
        || chat_id != reply.chat_id
        || thread_id != reply.thread_id
        || mentioned != reply.mentioned
        || group
            != (plan.activity.conversation.kind == cmaeg_core::activity::ConversationKind::Group)
        || plan.activity.actor.kind != cmaeg_core::activity::ActorKind::Human
        || plan.activity.actor.id != sender
        || plan.activity.occurred_at != occurred
        || super::message::original_id(&reply.identity, &message_id).ok()? != event.event_id
    {
        return None;
    }
    Some(RetainedSticker {
        sticker,
        reply: reply.clone(),
    })
}
impl Client {
    pub(crate) async fn send_received_sticker(
        &self,
        token: &Secret,
        proved: RetainedSticker,
        uuid: Option<&str>,
    ) -> Result<String, Error> {
        self.send_content(
            token,
            &proved.reply,
            "sticker",
            json!({"file_key":proved.sticker.file_key()}),
            uuid,
        )
        .await
    }
}
