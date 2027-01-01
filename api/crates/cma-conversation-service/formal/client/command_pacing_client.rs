use cma_conversation_service::agent_command_worker::pacing_rules::{
    channel_message, early_recheck, interactive_message, prompt_recheck, Actor, Sender, Source,
};
use vstd::prelude::*;

verus! {
    pub fn a_channel_message_has_both_marks() {
        let both = channel_message(Sender { actor: Actor::Channel, source: Source::Channel, message: true });
        let control = channel_message(Sender { actor: Actor::Channel, source: Source::Channel, message: false });
        let relayed = channel_message(Sender { actor: Actor::Human, source: Source::Channel, message: true });
        let posted = channel_message(Sender { actor: Actor::Channel, source: Source::Api, message: true });
        assert(both && !control && !relayed && !posted); // checks channel_message_rule with command_pacing_client::a_channel_message_has_both_marks in command_worker_rules::the_sender_sets_the_pace
    }

    pub fn fresh_chats_are_looked_at_early(first: bool) {
        let channel = early_recheck(Sender { actor: Actor::Channel, source: Source::Channel, message: true }, first);
        let api = early_recheck(Sender { actor: Actor::Api, source: Source::Api, message: true }, first);
        assert(channel && api == first); // checks early_recheck_rule with command_pacing_client::fresh_chats_are_looked_at_early in command_worker_rules::the_sender_sets_the_pace
    }

    pub fn a_person_or_client_waits_for_a_message() {
        let person = interactive_message(Sender { actor: Actor::Human, source: Source::UserInterface, message: true });
        let client = interactive_message(Sender { actor: Actor::Api, source: Source::Api, message: true });
        let stop = interactive_message(Sender { actor: Actor::Human, source: Source::UserInterface, message: false });
        let channel = interactive_message(Sender { actor: Actor::Channel, source: Source::Api, message: true });
        let trigger = interactive_message(Sender { actor: Actor::Human, source: Source::Other, message: true });
        assert(person && client && !stop && !channel && !trigger); // checks interactive_message_rule with command_pacing_client::a_person_or_client_waits_for_a_message in command_worker_rules::the_sender_sets_the_pace
    }

    pub fn a_channel_or_followed_stop_is_prompt(message: bool) {
        let channel = prompt_recheck(Sender { actor: Actor::Channel, source: Source::Channel, message }, 1);
        let after_stop = prompt_recheck(Sender { actor: Actor::Human, source: Source::Api, message }, 0);
        let ordinary = prompt_recheck(Sender { actor: Actor::Human, source: Source::Api, message }, 1);
        assert(channel && after_stop && !ordinary); // checks prompt_recheck_rule with command_pacing_client::a_channel_or_followed_stop_is_prompt in command_worker_rules::the_sender_sets_the_pace
    }
}
