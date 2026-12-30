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
