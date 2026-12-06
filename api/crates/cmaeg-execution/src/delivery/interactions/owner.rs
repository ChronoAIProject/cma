//! Pure immutable callback owner types and structural card/reply invariants.
//!
//! Consumer credential checks, channel lookup, and runtime admission remain
//! in the host runtime.

use cmaeg_core::{
    activity::{Activity, ActivityRouting, RouteResolution, SourceKind},
    channel::ProviderBinding,
    ids::{ConsumerId, ConversationId},
    seal::{EventRefPayload, ReplyAddress},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CallbackOwner {
    pub consumer: ConsumerId,
    pub provider: ProviderBinding,
    pub conversation_id: ConversationId,
    pub partition_key: String,
    pub routing: ActivityRouting,
    pub source: SourceKind,
}

/// Dispatch identity also represents a form issued to the default consumer.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DispatchOwner {
    pub consumer: Option<ConsumerId>,
    pub conversation_id: ConversationId,
    pub partition_key: String,
    pub routing: Option<ActivityRouting>,
}

impl From<CallbackOwner> for DispatchOwner {
    fn from(owner: CallbackOwner) -> Self {
        Self {
            consumer: Some(owner.consumer),
            conversation_id: owner.conversation_id,
            partition_key: owner.partition_key,
            routing: Some(owner.routing),
        }
    }
}

pub struct OwnerCard<'a> {
    pub consumer: Option<&'a ConsumerId>,
    pub callback_owner: Option<&'a CallbackOwner>,
}

pub fn valid(card: OwnerCard<'_>) -> bool {
    let Some(owner) = card.callback_owner else {
        return true;
    };
    card.consumer == Some(&owner.consumer)
        && !owner.consumer.is_default()
        && owner.routing.resolution == RouteResolution::Interaction
        && owner.routing.targets.len() == 1
        && owner.routing.targets[0].id == owner.consumer
        && owner.routing.source_id == owner.source.source_id()
        && owner.routing.causation.is_none()
        && owner.routing.rule_id.is_none()
        && owner.routing.addressing_bytes == 0
        && !owner.partition_key.is_empty()
        && owner.partition_key.len() <= 4096
}

pub fn reply_matches(event: &EventRefPayload, activity: &Activity) -> bool {
    match (&event.reply, &activity.source) {
        (ReplyAddress::NativeLark(reply), SourceKind::NativeLark(identity)) => {
            &reply.identity == identity
                && reply.chat_id == activity.conversation.id
                && reply.thread_id == activity.conversation.thread_id
                && activity.thread.is_none()
                && activity.actor.kind == cmaeg_core::activity::ActorKind::Human
        }

        (
            ReplyAddress::NyxidRelay {
                platform, route_id, ..
            },
            SourceKind::NyxidRelay {
                platform: source_platform,
                route_id: source_route,
            },
        ) => platform == source_platform && route_id == source_route,
        (
            ReplyAddress::Discord {
                bot_id, channel_id, ..
            },
            SourceKind::Discord { bot_id: source_bot },
        ) => bot_id == source_bot && channel_id == &activity.conversation.id,
        (
            ReplyAddress::Telegram {
                bot_id,
                chat_id,
                thread_id,
                ..
            },
            SourceKind::Telegram {
                platform: cmaeg_core::channel::Platform::Telegram,
                bot_id: source_bot,
            },
        ) => {
            bot_id == source_bot
                && chat_id == &activity.conversation.id
                && thread_id == &activity.conversation.thread_id
        }
        (
            ReplyAddress::Whatsapp {
                app_id,
                waba_id,
                phone_number_id,
                recipient_id,
                ..
            },
            SourceKind::Whatsapp {
                app_id: app,
                waba_id: account,
                phone_number_id: phone,
            },
        ) => {
            app_id == app
                && waba_id == account
                && phone_number_id == phone
                && recipient_id == &activity.actor.id
                && recipient_id == &activity.conversation.id
                && numeric(recipient_id)
                && activity.actor.kind == cmaeg_core::activity::ActorKind::Unknown
                && activity.conversation.kind == cmaeg_core::activity::ConversationKind::Private
                && activity.conversation.thread_id.is_none()
                && activity.thread.is_none()
        }
        _ => false,
    }
}

pub fn numeric(value: &str) -> bool {
    !value.is_empty() && value.len() <= 32 && value.bytes().all(|b| b.is_ascii_digit())
}
