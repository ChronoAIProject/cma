use cma_service_auth::{plan_after_refresh, plan_lookup, plan_refresh_publication, AfterRefresh, Lookup, RefreshStep};
use vstd::prelude::*;

verus! {

pub fn a_joiner_prefers_live_keys_and_checks_membership() {
    let retained = plan_after_refresh(false, Some(Ok(1u32)), Err(3u32));
    let missing = plan_after_refresh(false, Some(Err(())), Ok::<_, u32>(2u32));
    let leader = plan_after_refresh(true, Some(Ok(1u32)), Ok::<_, u32>(2u32));
    let expired = plan_after_refresh(false, None, Ok::<_, u32>(2u32));
    let refused = plan_after_refresh(false, None, Err::<u32, _>(3u32));
    assert(retained == AfterRefresh::Cached(1u32) && missing == AfterRefresh::UnknownKey && leader == AfterRefresh::CheckFetched(2u32) && expired == AfterRefresh::Recheck && refused == AfterRefresh::Failed(3u32)); // checks after_refresh_rule as key-after-refresh with lookup::a_joiner_prefers_live_keys_and_checks_membership in cache_uses_fresh_keys_during_refresh_and_refuses_unknown_keys_during_cooldown
}

pub fn check_lookup_order() {
    let hit = plan_lookup(Some((1u32, true)), Some(2u32), Some(3u32), Some(4u32));
    assert(hit == Lookup::Cached(1u32));
    let join = plan_lookup(Some((1u32, false)), Some(2u32), Some(3u32), Some(4u32));
    assert(join == Lookup::Join(2u32));
    let missing = plan_lookup(Some((1u32, false)), None::<u32>, Some(3u32), Some(4u32));
    assert(missing == Lookup::UnknownKey);
    let failure = plan_lookup(None::<(u32, bool)>, None::<u32>, Some(3u32), Some(4u32));
    assert(failure == Lookup::Cooldown(4u32, 3u32)); // checks lookup_plan as key-lookup with lookup::check_lookup_order in refresh_and_cooldown_preserve_the_cause_and_later_delay
    let throttled = plan_lookup(None::<(u32, bool)>, None::<u32>, Some(3u32), None::<u32>);
    assert(throttled == Lookup::Throttled);
    let refresh = plan_lookup(Some((1u32, false)), None::<u32>, None::<u32>, Some(4u32));
    assert(refresh == Lookup::StartRefresh);
}

pub fn check_refresh_publication_order() {
    let success = plan_refresh_publication(true);
    let ghost expected = seq![RefreshStep::InstallKeys, RefreshStep::ClearFailure,
        RefreshStep::UpdateGate, RefreshStep::Publish, RefreshStep::ClearFlight];
    assert(success@ == expected);
    let failure = plan_refresh_publication(false);
    let ghost expected = seq![RefreshStep::UpdateGate, RefreshStep::RecordFailure,
        RefreshStep::Publish, RefreshStep::ClearFlight];
    assert(failure@ == expected); // checks refresh_publication_rule as key-publication with lookup::check_refresh_publication_order in refresh_and_cooldown_preserve_the_cause_and_later_delay
}

}
