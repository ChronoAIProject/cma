//! Bounded authenticated facts; no edit or complete reaction-state inference.
use crate::{
    channels::resolver::ResolvedChannel,
    ingress::{
        admission::{admit, AdmissionFacts},
        launch::LaunchRequest,
    },
};
use cmaeg_core::{
    activity::{
        Activity, ActivityConversation, ActivityKind, Actor, ActorKind, ConversationKind,
        SourceKind,
    },
    channel::{NativeLarkReply, NativeLarkSource},
    cloudevent::CloudEvent,
    ids::{ConversationId, IdempotencyKey},
    seal::{EventRef, EventRefPayload, MasterKeyRing, ReplyAddress},
};
pub(crate) use cmaeg_lark::native_lark::message::{original_id, Message};
use serde_json::{json, Value};
use std::{sync::Arc, time::Instant};
pub(crate) fn extract(
    source: &NativeLarkSource,
    raw: &Value,
    now: i64,
) -> Result<Option<Message>, ()> {
    cmaeg_lark::native_lark::message::extract(
        source,
        raw,
        now,
        crate::ingress::quoted_context::lark(raw),
    )
}
pub(crate) fn admission(
    source: &NativeLarkSource,
    actor: &str,
    conversation: &ActivityConversation,
    mentioned: bool,
) -> Result<(), ()> {
    admit(
        &source.admission,
        &AdmissionFacts {
            receiving_bot_id: Some(&source.identity.bot_open_id),
            mentioned: Some(mentioned),
            sender_id: actor,
            chat_id: &conversation.id,
            is_group: conversation.kind != ConversationKind::Private,
            is_bot_sender: false,
            is_system: false,
            addressed: Some(mentioned),
        },
    )
    .map_err(|_| ())
}
pub(crate) struct Original<'a> {
    pub activity: &'a Activity,
    pub original_event: &'a str,
    pub reply: &'a NativeLarkReply,
    pub author: Actor,
}
pub(crate) fn launch(
    channel: Arc<ResolvedChannel>,
    source: &NativeLarkSource,
    message: &Message,
    original: Option<Original<'_>>,
    keys: &MasterKeyRing,
    received: Instant,
    now: i64,
) -> Result<LaunchRequest, ()> {
    let event_id = message.event_id(&source.identity)?;
    let occurred_at =
        time::OffsetDateTime::from_unix_timestamp_nanos(message.occurred_ms() as i128 * 1_000_000)
            .map_err(|_| ())?
            .format(&time::format_description::well_known::Rfc3339)
            .map_err(|_| ())?;
    let credentials = channel.definition.secrets.native_lark.as_ref().ok_or(())?;
    let revision = super::revision(source, credentials);
    let (kind, actor, conversation, reply) = match message {
        Message::Text {
            message_id,
            chat_id,
            sender,
            text,
            resources,
            received_sticker,
            group,
            thread_id,
            mentioned,
            ..
        } => {
            let conversation = ActivityConversation {
                id: chat_id.clone(),
                kind: if *group {
                    ConversationKind::Group
                } else {
                    ConversationKind::Private
                },
                thread_id: thread_id.clone(),
            };
            admission(source, sender, &conversation, *mentioned)?;
            (
                ActivityKind::Message {
                    text: text.clone(),
                    attachments: received_sticker.as_ref().map_or_else(
                        || super::content::attachments(resources, message_id, &revision),
                        |sticker| vec![sticker.attachment(message_id)],
                    ),
                    mentions_bot: *mentioned,
                    reply_to: None,
                    quoted_message: None,
                    album_id: None,
                },
                Actor {
                    id: sender.clone(),
                    display_name: None,
                    kind: ActorKind::Human,
                },
                conversation,
                NativeLarkReply {
                    mentioned: *mentioned,
                    identity: source.identity.clone(),
                    chat_id: chat_id.clone(),
                    message_id: message_id.clone(),
                    thread_id: thread_id.clone(),
                    revision,
                },
            )
        }
        _ => {
            let original = original.ok_or(())?;
            if original.reply.revision != revision || original.reply.identity != source.identity {
                return Err(());
            }
            let mentioned = original.reply.mentioned;
            if original.author.kind == ActorKind::Human {
                admission(
                    source,
                    &original.author.id,
                    &original.activity.conversation,
                    mentioned,
                )?;
            }
            let mut data = json!({"message_id":message.message_id(),"original_event_id":original.original_event,"original_author":original.author});
            let (kind, actor) = match message {
                Message::Recall { chat_id, role, .. } => {
                    if chat_id != &original.reply.chat_id {
                        return Err(());
                    }
                    data["recall_type"] = role.clone().into();
                    (
                        "cma.message.deleted.v1",
                        Actor {
                            id: "unknown".into(),
                            kind: ActorKind::Unknown,
                            display_name: None,
                        },
                    )
                }
                Message::Reaction {
                    sender,
                    emoji,
                    added,
                    ..
                } => {
                    admission(source, sender, &original.activity.conversation, mentioned)?;
                    data["operation"] = if *added { "add" } else { "remove" }.into();
                    data["reaction"] = json!({"type":"emoji","emoji_type":emoji});
                    (
                        "cma.message.reaction.updated.v1",
                        Actor {
                            id: sender.clone(),
                            kind: ActorKind::Human,
                            display_name: None,
                        },
                    )
                }
                _ => return Err(()),
            };
            (
                ActivityKind::Event {
                    ce: CloudEvent {
                        specversion: "1.0".into(),
                        id: event_id.to_string(),
                        source: format!(
                            "native-lark:{}:{}",
                            source.identity.region.as_str(),
                            source.identity.app_id
                        ),
                        r#type: kind.into(),
                        time: Some(occurred_at.clone()),
                        subject: Some(message.message_id().into()),
                        datacontenttype: Some("application/json".into()),
                        dataschema: None,
                        data: Some(data),
                        extensions: Default::default(),
                    },
                    attachments: vec![],
                },
                actor,
                original.activity.conversation.clone(),
                original.reply.clone(),
            )
        }
    };
    if channel.definition.partition.key == cmaeg_core::channel::PartitionKey::Thread
        && conversation.thread_id.is_none()
    {
        return Err(());
    }
    let activity = Activity {
        schema_version: 1,
        thread: None,
        event_id: event_id.clone(),
        kind,
        actor,
        conversation,
        occurred_at,
        source: SourceKind::NativeLark(source.identity.clone()),
        routing: None,
    };
    activity.validate().map_err(|_| ())?;
    let partition_key = activity.partition_key(&channel.definition.partition);
    let conversation_id = ConversationId::derive(
        keys,
        &channel.id,
        channel.definition.partition.version,
        &partition_key,
    );
    let event_ref = EventRef::seal(
        &EventRefPayload {
            v: 1,
            activity_sha256: Some(cmaeg_core::seal::event_ref::activity_digest(&activity)),
            channel_id: channel.id.clone(),
            record_id: channel.definition.record_id.clone(),
            event_id: event_id.clone(),
            partition_key,
            conversation_id: conversation_id.clone(),
            expires_at: now + 1800,
            reply: ReplyAddress::NativeLark(reply),
            consumer: None,
            lineage: None,
            telegram_admission: None,
        },
        keys,
    )
    .map_err(|_| ())?;
    Ok(LaunchRequest {
        timing: None,
        consumer: None,
        trace: tracing::Span::current(),
        channel,
        activity,
        conversation_id,
        event_ref,
        idempotency_key: IdempotencyKey::from_event(&event_id),
        received_at: received,
    })
}
