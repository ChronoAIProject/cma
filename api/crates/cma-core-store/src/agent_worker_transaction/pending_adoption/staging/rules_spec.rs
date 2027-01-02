verus! {

#[verifier::prophetic]
pub open spec fn adoption_work_lease_rule<'a, F: Fn(&'a str, &'a str) -> bool>(
    expires: Option<&'a str>, now: &'a str, later: F, result: bool,
) -> bool {
    match expires {
        Some(expires) => later.ensures((expires, now), result),
        None => !result,
    }
}

pub open spec fn adoption_admission_rule(
    same_witness: bool, same_earlier: bool, enabled: bool, result: AdmissionStep,
) -> bool {
    &&& result is Reuse <==> same_witness
    &&& result is Admit <==> !same_witness && same_earlier && enabled
}

pub open spec fn adoption_gate_rule(selected: bool, replaces: bool, result: GateStep) -> bool {
    &&& result is Admit <==> selected
    &&& result is Skip <==> !selected && !replaces
}

pub open spec fn adoption_marker_rule<W>(earlier: Option<W>, permitted: bool, result: Replaced<W>) -> bool {
    match earlier {
        None => result is Nothing,
        Some(witness) => if permitted { result == Replaced::Witness(witness) } else { result is Refused },
    }
}

pub open spec fn adoption_admission_end_rule<E>(
    resolution: CommitResolution<E>, fresh: bool, result: AdmissionEnd,
) -> bool {
    &&& result.admitted <==> resolution is Committed
    &&& match resolution {
        CommitResolution::Committed => result.count == Some((Stage::Admitted, if fresh { Outcome::Committed } else { Outcome::Replay })),
        CommitResolution::Unknown(_) => result.count == Some((Stage::Blocked, Outcome::Unknown)),
        CommitResolution::Retry(_) => result.count == Some((Stage::Blocked, Outcome::KnownAbort)),
        CommitResolution::Failed(_) => result.count is None,
    }
}

pub open spec fn adoption_error_rule<D, E>(error: AdmissionError<D, E>, conflict: D, unavailable: D, result: D) -> bool {
    match error {
        AdmissionError::Domain(error) => result == error,
        AdmissionError::AgentDuplicate => result == conflict,
        AdmissionError::Driver(_) => result == unavailable,
    }
}

pub open spec fn adoption_position_guard_rule<M>(
    agent: &str, schema: i64, position: (i64, i64, i64), holder: &str, expires: &str, marker: M,
    guard: &AdoptionPosition<'_, M>,
) -> bool {
    &&& guard.agent@ == agent@
    &&& guard.schema == schema
    &&& (guard.revision, guard.sequence, guard.fence) == position
    &&& guard.holder@ == holder@
    &&& guard.expires@ == expires@
    &&& guard.marker == marker
}

}
