verus! {

pub open spec fn adoption_concern_rule(publication: bool, pending: bool, marked: bool, result: bool) -> bool {
    result <==> publication || (pending && marked)
}

pub open spec fn adoption_stored_step_rule(
    stored: u64, expected: u64, state: State, segmented: bool, pending: bool, result: StoredStep,
) -> bool {
    &&& result is Replay <==> stored == expected && state is Published
    &&& result is Restage <==> stored == expected && state is Admitted && !segmented
    &&& result is Replace <==> stored != expected && !(state is Published) && pending
    &&& result is Continue <==> stored != expected && (state is Published || !pending)
}

pub open spec fn adoption_takeover_rule(publication: bool, enabled: bool, permitted: bool, result: bool) -> bool {
    result <==> {
        &&& publication
        &&& enabled
        &&& permitted
    }
}

pub open spec fn adoption_fresh_rule<P>(
    publication: bool, observed: Option<P>, segmented: bool, enabled: bool, pending: bool, result: Option<P>,
) -> bool {
    if publication && !segmented && enabled && pending {
        result == observed
    } else {
        result is None
    }
}

pub open spec fn adoption_ordinary_rule<W>(replaced: Option<W>, result: bool) -> bool {
    result <==> replaced is None
}

pub open spec fn adoption_replay_rule<R>(recorded: Option<R>, result: bool) -> bool {
    result <==> recorded is Some
}

pub open spec fn adoption_event_rule<K>(sequence: Option<u64>, event: Option<K>, result: EventProof<K>) -> bool {
    match (sequence, event) {
        (None, None) => result is Absent,
        (Some(at), Some(kind)) => result == EventProof::Stored(at, kind),
        _ => result is Refused,
    }
}

pub open spec fn adoption_capacity_rule(capacity: AppendCapacity, result: bool) -> bool {
    result <==> capacity is Normal
}

pub open spec fn adoption_count_rule(selected: Option<bool>, result: (Stage, Outcome)) -> bool {
    match selected {
        Some(true) => result.0 is Eligible && result.1 is Observed,
        Some(false) => result.0 is Skipped && result.1 is Observed,
        None => result.0 is Blocked && result.1 is Refused,
    }
}

}
