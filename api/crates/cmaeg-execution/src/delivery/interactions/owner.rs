//! Pure immutable callback owner types and structural card invariants.
//!
//! Consumer credential checks, reply-address matching, channel lookup, and
//! runtime admission remain in the host runtime.

use cmaeg_core::{
    activity::{ActivityRouting, RouteResolution, SourceKind},
    channel::ProviderBinding,
    ids::{ConsumerId, ConversationId},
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

pub fn numeric(value: &str) -> bool {
    !value.is_empty() && value.len() <= 32 && value.bytes().all(|b| b.is_ascii_digit())
}
