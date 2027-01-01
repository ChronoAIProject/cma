verus! {
    pub open spec fn published_end_rule(end: PublishedEnd, closes: bool) -> bool {
        closes <==> {
            &&& end.ready && !end.in_turn
            &&& end.interrupt
            &&& end.turn_before == Some(end.turn)
            &&& end.generation_before == Some(end.generation)
        }
    }

    pub open spec fn turn_end_rule(ended: Option<u64>, turn: u64, ends: bool) -> bool {
        ends <==> ended == Some(turn)
    }

    pub open spec fn final_stop_rule(completed: bool, written: bool, observed: bool, last: bool) -> bool {
        last <==> if completed { written } else { observed }
    }

    pub open spec fn eligible_stop_rule(several: bool, recovery: bool, parked: bool, rechecked: bool, eligible: bool) -> bool {
        eligible <==> !several && (!recovery ==> !parked && !rechecked)
    }

    pub open spec fn open_stop_rule(stop: OpenStop<'_>, agent_created_at: &str, fenced_at: &str, cutoff: u64, holds: bool) -> bool {
        holds <==> {
            &&& stop.in_progress
            &&& stop.same_as_read matches Some(same) ==> same
            &&& stop.same_owner
            &&& stop.agent_created_at@ == agent_created_at@
            &&& stop.fenced_at@ == fenced_at@
            &&& stop.observed_at matches Some(observed) ==> observed < cutoff
        }
    }

    pub open spec fn stopped_message_rule(
        ended: bool, completed: bool, recovery: bool, message: Option<SentCommand>, stop: SentCommand, holds: bool,
    ) -> bool {
        holds <==> {
            &&& ended ==> recovery && completed
            &&& message is Some
            &&& message->0.generation == stop.generation
            &&& message->0.sequence < stop.sequence
        }
    }

    pub open spec fn missed_stop_rule(recovery: bool, held: Option<bool>, step: MissedStop) -> bool {
        step == if !recovery || held == Some(true) {
            MissedStop::Write
        } else if held is None {
            MissedStop::FenceParent
        } else {
            MissedStop::Conflict
        }
    }
}
