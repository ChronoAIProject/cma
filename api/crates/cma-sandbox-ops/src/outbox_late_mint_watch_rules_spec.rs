verus! {

pub open spec fn capped_time(time: int) -> int {
    if time > i64::MAX { i64::MAX as int } else { time }
}

pub open spec fn new_watch_times_rule(targets: usize, settled: i64, delay: i64, horizon: i64, result: Option<WatchTimes>) -> bool {
    match result {
        Some(times) => targets > 0 && 0 < delay <= horizon
            && times.next_patrol_at_ms as int == capped_time(settled + delay)
            && times.expires_at_ms as int == capped_time(settled + horizon),
        None => targets == 0 || delay <= 0 || horizon < delay,
    }
}

pub open spec fn watch_has_targets_rule(targets: usize, result: bool) -> bool {
    result <==> targets > 0
}

pub open spec fn watch_is_active_rule(status: &str, result: bool) -> bool {
    result <==> status@ == "active"@
}

pub open spec fn watch_revision_rule(attempts: u64, revision: Option<i64>, claimed: bool, result: WatchRevision) -> bool {
    match result {
        WatchRevision::Claimed(number) => revision is Some && revision->0 > 0 && number as int == revision->0 as int,
        WatchRevision::Malformed => revision is Some && revision->0 <= 0,
        WatchRevision::Missing => revision is None && (attempts > 0 || claimed),
        WatchRevision::Unclaimed => revision is None && attempts == 0 && !claimed,
    }
}

pub open spec fn watch_claim_lease_rule(lease_until_ms: i64, result: bool) -> bool {
    result <==> lease_until_ms > 0
}

pub open spec fn key_is_in(keys: Seq<&str>, key: &str) -> bool {
    exists|i: int| 0 <= i < keys.len() && (#[trigger] keys[i])@ == key@
}

pub open spec fn all_in(keys: Seq<&str>, by: Seq<&str>) -> bool {
    forall|i: int| 0 <= i < keys.len() ==> #[trigger] key_is_in(by, keys[i])
}

pub open spec fn revoked_keys_agree_rule(stored: Seq<&str>, expected: Seq<&str>, result: bool) -> bool {
    result <==> (expected.len() > 0 && all_in(stored, expected) && all_in(expected, stored))
}

pub open spec fn target_was_exhausted_rule(status: LateMintTargetStatus, result: bool) -> bool {
    result <==> status is Exhausted
}

pub open spec fn stored_watch_end_rule(label: &str, result: StoredWatchEnd) -> bool {
    &&& (result is Exhausted <==> label@ == "exhausted"@)
    &&& (result is Revoked <==> label@ == "revoked"@)
}

pub open spec fn any_target_exhausted_rule(targets: Seq<EndedTarget>, result: bool) -> bool {
    result <==> exists|i: int| 0 <= i < targets.len() && (#[trigger] targets[i]).exhausted
}

pub open spec fn closed_watch_rule(watch: EndedWatch<'_>, result: bool) -> bool {
    result <==> (!watch.claimed
        && watch.created_at_ms < watch.expires_at_ms
        && watch.targets@.len() > 0
        && (forall|i: int| 0 <= i < watch.targets@.len() ==> (#[trigger] watch.targets@[i]).closed)
        && match watch.end {
            WatchEnd::Exhausted { at_ms } => watch.expires_at_ms <= at_ms
                && forall|i: int| 0 <= i < watch.targets@.len() ==> (#[trigger] watch.targets@[i]).exhausted,
            WatchEnd::Revoked { in_time, same_keys } => in_time && same_keys,
        })
}

}
