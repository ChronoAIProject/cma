//! Validate the original actor attribution retained with a channel mutation.

use cma_types::resource_access::ResourceActor;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("actor_rules_spec.rs");

#[allow(clippy::needless_as_bytes, reason = "Verus uses the UTF-8 byte view")]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures channel_actor_text_rule(value, result)))]
pub fn channel_actor_text(value: &str) -> bool {
    value.as_bytes().len() <= 256
        && value.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(found: bool => ensures found == !scalar.is_whitespace()))]
            |scalar: char| !scalar.is_whitespace(),
        )
        && !value.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(found: bool => ensures found == channel_actor_control(scalar)))]
            |scalar: char| scalar <= '\u{1f}' || ('\u{7f}'..='\u{9f}').contains(&scalar),
        )
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_channel_actor_rule(actor, result)))]
pub fn valid_actor(actor: &ResourceActor) -> bool {
    match actor {
        ResourceActor::Human { subject } => channel_actor_text(subject.as_str()),
        ResourceActor::Api {
            subject,
            delegation_id,
        } => {
            channel_actor_text(subject.as_str())
                && match delegation_id {
                    None => true,
                    Some(id) => channel_actor_text(id.as_str()),
                }
        }
        ResourceActor::Channel {
            bridge_id,
            grant_id,
            platform,
            chat_id,
            sender_id,
        } => {
            channel_actor_text(bridge_id.as_str())
                && channel_actor_text(grant_id.as_str())
                && channel_actor_text(platform.as_str())
                && channel_actor_text(chat_id.as_str())
                && channel_actor_text(sender_id.as_str())
        }
        ResourceActor::Trigger { .. } => false,
    }
}

// Rule — Replay requires the exact retained actor variant and every actor identity field.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exact_replay_actor_rule(left, right, result)))]
pub fn same_channel_actor(left: &ResourceActor, right: &ResourceActor) -> bool {
    use ResourceActor::{Api, Channel, Human, Trigger};

    match (left, right) {
        (Human { subject: left }, Human { subject: right }) => left.as_str() == right.as_str(),
        (
            Api { subject: left, delegation_id: left_delegation },
            Api { subject: right, delegation_id: right_delegation },
        ) => {
            left.as_str() == right.as_str()
                && match (left_delegation, right_delegation) {
                    (None, None) => true,
                    (Some(left), Some(right)) => left.as_str() == right.as_str(),
                    _ => false,
                }
        }
        (
            Trigger { subject: left, launch_id: left_launch },
            Trigger { subject: right, launch_id: right_launch },
        ) => left.as_str() == right.as_str() && left_launch.as_str() == right_launch.as_str(),
        (
            Channel {
                bridge_id: left_bridge,
                grant_id: left_grant,
                platform: left_platform,
                chat_id: left_chat,
                sender_id: left_sender,
            },
            Channel {
                bridge_id: right_bridge,
                grant_id: right_grant,
                platform: right_platform,
                chat_id: right_chat,
                sender_id: right_sender,
            },
        ) => {
            left_bridge.as_str() == right_bridge.as_str()
                && left_grant.as_str() == right_grant.as_str()
                && left_platform.as_str() == right_platform.as_str()
                && left_chat.as_str() == right_chat.as_str()
                && left_sender.as_str() == right_sender.as_str()
        }
        _ => false,
    }
}
