//! How soon a message is looked at again, from who sent it and through what.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("pacing_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Actor {
    Human,
    Api,
    Channel,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Source {
    UserInterface,
    Api,
    Channel,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Sender {
    pub actor: Actor,
    pub source: Source,
    pub message: bool,
}

// Rule — A channel message is a message of a channel actor through a channel.
#[cfg_attr(verus_keep_ghost, verus_spec(channel => ensures channel_message_rule(sender, channel)))]
pub fn channel_message(sender: Sender) -> bool {
    sender.message
        && matches!(sender.actor, Actor::Channel)
        && matches!(sender.source, Source::Channel)
}

// Rule — A transient refusal is looked at again early only for a channel message and for a first message.
#[cfg_attr(verus_keep_ghost, verus_spec(early => ensures early_recheck_rule(sender, first_message, early)))]
pub fn early_recheck(sender: Sender, first_message: bool) -> bool {
    first_message || channel_message(sender)
}

// Rule — A person or an API client waits for a message that came through the user interface or the API.
#[cfg_attr(verus_keep_ghost, verus_spec(interactive => ensures interactive_message_rule(sender, interactive)))]
pub fn interactive_message(sender: Sender) -> bool {
    sender.message
        && matches!(sender.actor, Actor::Human | Actor::Api)
        && matches!(sender.source, Source::UserInterface | Source::Api)
}

// Rule — A command of a channel actor through a channel, and the message that follows a Stop, are looked at again at once after a preparation.
#[cfg_attr(verus_keep_ghost, verus_spec(prompt => ensures prompt_recheck_rule(sender, queue_priority, prompt)))]
pub fn prompt_recheck(sender: Sender, queue_priority: u8) -> bool {
    queue_priority == 0
        || (matches!(sender.actor, Actor::Channel) && matches!(sender.source, Source::Channel))
}
