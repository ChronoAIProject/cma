verus! {

pub open spec fn lost_revive_recoverable_rule(
    paused: bool, runtime: bool, in_flight: bool, lease: Option<LostReviveLease>, recovers: bool,
) -> bool {
    recovers == (paused && !runtime && !in_flight && lease is Some
        && lease->0.phase is FencingRollback && lease->0.runtime_lost)
}

pub open spec fn revive_rollback_dispatch_rule(
    reviving: bool, runtime: bool, current: bool, runtime_lost: bool, rolls_back: bool,
) -> bool {
    rolls_back == (reviving && !runtime && current && runtime_lost)
}

pub open spec fn lost_revive_child_rule(
    parked_is_successor: Option<bool>, child: LostReviveChild,
) -> bool {
    &&& (child is Install) == (parked_is_successor is None)
    &&& (child is Keep) == (parked_is_successor == Some(true))
}

pub open spec fn command_receipt_named_rule(
    stored: Option<&str>, digest: &str, named: bool,
) -> bool {
    named == (stored is Some && stored->0@ == digest@)
}

} // verus!
