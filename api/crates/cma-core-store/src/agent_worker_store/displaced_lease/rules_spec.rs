verus! {

pub open spec fn agent_lease_release_rule(owner: &str, fence: u64, release: LeaseRelease) -> bool {
    match release {
        LeaseRelease::Unowned => owner@.len() == 0,
        LeaseRelease::Unreadable => owner@.len() > 0 && fence > i64::MAX,
        LeaseRelease::Held { fence: held } => owner@.len() > 0 && held as int == fence as int,
    }
}

/// The end that the server stores when its time is `now`.
pub open spec fn stored_end(ended: EndedLease, now: int) -> int {
    let before = now - ended.before_now_ms;
    if before > ended.first_ms { before } else { ended.first_ms as int }
}

pub open spec fn agent_lease_end_rule(ended: EndedLease) -> bool {
    &&& ended.first_ms == 1 && ended.before_now_ms == 1_000
    &&& forall|now: int| now > 1 ==> 0 < #[trigger] stored_end(ended, now) < now
}

}
