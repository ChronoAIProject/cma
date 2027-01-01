verus! {
    pub open spec fn paused_turn_rule(
        pause: bool, cutoff: TurnCutoff<'_>, agent: &str, last_seq: u64, active_turn: Option<u64>, ends: bool,
    ) -> bool {
        ends <==> {
            &&& pause
            &&& cutoff.agent@ == agent@
            &&& cutoff.sequence > last_seq
            &&& active_turn == Some(cutoff.turn)
        }
    }

    pub open spec fn stopped_agent_rule(
        stored: TurnAgent<'_>, previous: TurnAgent<'_>, in_turn: bool, last_seq: u64, cutoff: u64, stopped: bool,
    ) -> bool {
        stopped <==> {
            &&& stored.owner@ == previous.owner@
            &&& stored.sandbox@ == previous.sandbox@
            &&& stored.created_at@ == previous.created_at@
            &&& stored.conversation is Some <==> previous.conversation is Some
            &&& stored.conversation is Some && previous.conversation is Some ==> stored.conversation->0@ == previous.conversation->0@
            &&& stored.generation == previous.generation
            &&& !in_turn
            &&& last_seq >= cutoff
        }
    }

    pub open spec fn paused_message_rule(several: bool, message: Option<PausedMessage>, last_seq: u64, step: PausedMessageStep) -> bool {
        step == if several {
            PausedMessageStep::Conflict
        } else {
            match message {
                None => PausedMessageStep::Without,
                Some(message) => if message.ended {
                    if message.same_interruption { PausedMessageStep::Confirm } else { PausedMessageStep::Conflict }
                } else if message.dispatched_at matches Some(sequence) && sequence <= last_seq {
                    PausedMessageStep::Interrupt
                } else {
                    PausedMessageStep::Conflict
                },
            }
        }
    }

    pub open spec fn stop_lease_rule(held: Option<ClaimIdentity<'_>>, sent_by: ClaimIdentity<'_>, ends: bool) -> bool {
        ends <==> {
            &&& held is Some
            &&& held->0.agent@ == sent_by.agent@
            &&& held->0.command@ == sent_by.command@
            &&& held->0.holder@ == sent_by.holder@
            &&& held->0.fence == sent_by.fence
        }
    }

    pub open spec fn interrupted_message_rule(interrupted: bool, same_outcome: bool, sent_to: Option<u64>, generation: Option<u64>, holds: bool) -> bool {
        holds <==> interrupted && same_outcome && sent_to is Some && sent_to == generation
    }

    pub open spec fn retained_cutoff_rule(created_at: &str, stopped: &str, last_seq: u64, cutoff: u64, retained: bool) -> bool {
        retained <==> created_at@ == stopped@ && cutoff <= last_seq
    }

    pub open spec fn stored_interruption_rule(found: Option<bool>, stored: bool) -> bool {
        stored <==> found is Some && found->0
    }
}
