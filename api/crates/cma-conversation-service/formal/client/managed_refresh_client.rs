use vstd::prelude::*;
use cma_conversation_service::managed_refresh::rules::{guidance, guidance_entry, refresh_cooldown};

verus! {

pub fn check_guidance(revision: Option<u64>, text: &[u8], prior: &[String]) {
    let sample: &[u8] = &[120u8];
    let blank: &[u8] = &[];
    let none: &[String] = &[];
    proof {
        assert(guidance_entry(blank, none, 0).len() == 0);
        assert forall|i: int| 0 <= i <= none@.len() implies
            0 < (#[trigger] guidance_entry(sample, none, i)).len() <= 16384
            && forall|j: int| 0 <= j < guidance_entry(sample, none, i).len() ==>
                (#[trigger] guidance_entry(sample, none, i)[j]) != 0 by {
            assert(i == 0);
        }
    }
    let accepted = guidance(Some(1), sample, none);
    let refused = guidance(None, blank, none);
    let unset = guidance(Some(0), sample, none);
    let observed = guidance(revision, text, prior);
    proof { assert(guidance_entry(text, prior, 0) == text@); }
    assert(accepted && !refused && !unset && (observed ==> revision != Some(0u64) && 0 < text@.len() <= 16384 && prior@.len() <= 8)); // checks guidance_rule with managed_refresh_client::check_guidance in managed_refresh::managed_refresh_keeps_boundary_and_cooldown
}

pub fn check_refresh_cooldown(times: Option<(u64, u64)>) {
    let still_wait = refresh_cooldown(Some((100, 129)));
    let can_retry = refresh_cooldown(Some((100, 130)));
    let no_time = refresh_cooldown(None);
    let observed = refresh_cooldown(times);
    assert(still_wait && !can_retry && !no_time && (observed ==> times is Some && ((times->Some_0).1 as int) < (times->Some_0).0 as int + 30)); // checks refresh_cooldown_rule with managed_refresh_client::check_refresh_cooldown in managed_refresh::managed_refresh_keeps_boundary_and_cooldown
}

}
