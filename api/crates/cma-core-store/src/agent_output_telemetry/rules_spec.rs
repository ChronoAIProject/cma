verus! {
    pub open spec fn record_refusal_rule(seen: RefusalEvidence, result: RecordRefusal) -> bool {
        match result {
            RecordRefusal::Unavailable => seen.unavailable,
            RecordRefusal::StaleGeneration => seen.stale_generation && !seen.unavailable,
            RecordRefusal::Capacity => seen.capacity && !seen.unavailable && !seen.stale_generation,
            RecordRefusal::TargetChanged => seen.target_changed
                && !seen.unavailable && !seen.stale_generation && !seen.capacity,
            RecordRefusal::Other => !seen.target_changed
                && !seen.unavailable && !seen.stale_generation && !seen.capacity,
        }
    }

    pub open spec fn attempt_name_rule(refusal: Option<RecordRefusal>, name: &str) -> bool {
        name@ == (match refusal {
            None => "recorded"@,
            Some(RecordRefusal::Unavailable) => "unavailable"@,
            Some(RecordRefusal::StaleGeneration) => "stale_generation"@,
            Some(RecordRefusal::Capacity) => "capacity"@,
            Some(RecordRefusal::TargetChanged) => "rejected"@,
            Some(RecordRefusal::Other) => "rejected"@,
        })
    }

    pub open spec fn refusal_outcome_rule<T>(refusal: RecordRefusal, names: TerminalOutcomes<T>, result: T) -> bool {
        &&& refusal == RecordRefusal::Unavailable ==> result == names.unavailable
        &&& refusal == RecordRefusal::StaleGeneration ==> result == names.owner_changed
        &&& refusal == RecordRefusal::TargetChanged ==> result == names.target_changed
        &&& (refusal == RecordRefusal::Capacity || refusal == RecordRefusal::Other) ==> result == names.aborted
    }

    pub open spec fn terminal_outcome_rule<T>(closed: bool, refusal: Option<RecordRefusal>, unknown_commit: bool, names: TerminalOutcomes<T>, result: T) -> bool {
        if closed {
            result == names.recorded
        } else {
            match refusal {
                None => result == names.target_changed,
                Some(refusal) => if refusal == RecordRefusal::Unavailable && unknown_commit {
                    result == names.unknown_commit
                } else {
                    refusal_outcome_rule(refusal, names, result)
                },
            }
        }
    }

    pub open spec fn retry_outcome_rule<T>(unknown_commit: bool, names: TerminalOutcomes<T>, result: T) -> bool {
        result == if unknown_commit { names.unknown_commit } else { names.unavailable }
    }

    pub open spec fn retry_record_rule(before: RetryRecord, unknown_commit: bool, after: RetryRecord) -> bool {
        &&& before.count < u16::MAX ==> after.count == before.count + 1
        &&& before.count == u16::MAX ==> after.count == u16::MAX
        &&& after.unknown_commit == (before.unknown_commit || unknown_commit)
    }

    pub open spec fn first_known_rule<T>(first: Option<T>, second: Option<T>, result: Option<T>) -> bool {
        result == if first is Some { first } else { second }
    }

    pub open spec fn published_confirmation_rule<T>(closed: bool, confirmed: Option<T>, result: Option<T>) -> bool {
        result == if closed { confirmed } else { None }
    }

    pub open spec fn observed_update_rule<O, I>(observer: Option<O>, identity: Option<I>, result: Option<(O, I)>) -> bool {
        match result {
            Some(found) => observer == Some(found.0) && identity == Some(found.1),
            None => observer is None || identity is None,
        }
    }

    pub open spec fn ended_turn(event: LogEvent) -> Option<u64> {
        match event {
            LogEvent::TurnCompleted(turn) => Some(turn),
            LogEvent::TurnInterrupted(turn) => Some(turn),
            LogEvent::TurnFailed(turn) => Some(turn),
            _ => None,
        }
    }

    pub open spec fn closing_entry_rule(turn_closed: bool, events: Seq<LogEvent>, result: Option<(usize, u64)>) -> bool {
        match result {
            Some(found) => turn_closed && found.0 < events.len()
                && ended_turn(events[found.0 as int]) == Some(found.1)
                && (forall |i: int| 0 <= i < found.0 ==> ended_turn(events[i]) is None),
            None => turn_closed ==> (forall |i: int| 0 <= i < events.len() ==> ended_turn(events[i]) is None),
        }
    }
}
