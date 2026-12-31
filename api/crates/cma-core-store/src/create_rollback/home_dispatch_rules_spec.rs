verus! {

pub open spec fn home_send_window_rule(phase: OpExecPhase, window: Option<&'static str>) -> bool {
    &&& (window is Some) == (phase is Executing)
    &&& window matches Some(operator) ==> operator@ == "$lt"@
}

pub open spec fn home_expiry_window_rule(
    kind: MajorOpKind, native_volume: bool, window: Option<&'static str>,
) -> bool {
    &&& (window is Some) == (kind is ProvisionSandbox && !native_volume)
    &&& window matches Some(operator) ==> operator@ == "$gte"@
}

pub open spec fn home_unbound_rule(home: HomeAttachments, unbound: bool) -> bool {
    !unbound == (home.released || home.has_receipt || home.has_native_pool || home.native_volume)
}

pub open spec fn original_send_rule(
    dispatch_matches: bool, origin_matches: bool, retained: bool,
) -> bool {
    !retained == (!dispatch_matches || !origin_matches)
}

pub open spec fn home_replay_rule(marker: HomeMarker, answered: bool, step: HomeReplayStep) -> bool {
    &&& (step is Refuse) == (marker is Foreign)
    &&& (step is ReadAnswer) == (!(marker is Foreign) && answered)
}

pub open spec fn home_answer_rule(
    custody_matches: bool, original_matches: bool, accepted: bool,
) -> bool {
    !accepted == (!custody_matches || !original_matches)
}

pub open spec fn home_answer_write_rule(
    written: bool, custody_exists: bool, outcome: HomeAnswerWrite,
) -> bool {
    &&& (outcome is Applied) == written
    &&& (outcome is Superseded) == !(written || custody_exists)
}

} // verus!
