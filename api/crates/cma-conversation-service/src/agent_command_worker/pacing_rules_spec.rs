verus! {
    pub open spec fn channel_message_rule(sender: Sender, channel: bool) -> bool {
        channel <==> sender == (Sender { actor: Actor::Channel, source: Source::Channel, message: true })
    }

    pub open spec fn early_recheck_rule(sender: Sender, first_message: bool, early: bool) -> bool {
        early <==> first_message || channel_message_rule(sender, true)
    }

    pub open spec fn interactive_message_rule(sender: Sender, interactive: bool) -> bool {
        interactive <==> {
            &&& sender.message
            &&& sender.actor is Human || sender.actor is Api
            &&& sender.source is UserInterface || sender.source is Api
        }
    }

    pub open spec fn prompt_recheck_rule(sender: Sender, queue_priority: u8, prompt: bool) -> bool {
        prompt <==> queue_priority == 0 || (sender.actor is Channel && sender.source is Channel)
    }
}
