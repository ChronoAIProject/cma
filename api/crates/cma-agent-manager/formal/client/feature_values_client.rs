use cma_agent_manager::{machine_canary_matches, sandbox_detail_timings};
use vstd::prelude::*;

verus! {

pub fn check_detail_timings(raw: Option<&str>) {
    let enabled = sandbox_detail_timings(raw);
    let ghost claim = match raw {
        None => enabled == Some(true),
        Some(value) if value@ == "true"@ => enabled == Some(true),
        Some(value) if value@ == "false"@ => enabled == Some(false),
        Some(_) => enabled is None,
    };
    assert(claim); // checks sandbox_detail_timings_rule as sandbox_detail_timings_rule with feature_values_client::check_detail_timings in startup_boundary::graduated_defaults_and_startup_refusals_preserve_precedence
    let absent = sandbox_detail_timings(None);
    let off = sandbox_detail_timings(Some("false"));
    let invalid = sandbox_detail_timings(Some(" false"));
    proof {
        reveal_strlit("true");
        reveal_strlit("false");
        reveal_strlit(" false");
    }
    assert(absent == Some(true) && off == Some(false) && invalid is None);
}

pub fn check_canary(requested: Option<u128>, expected: u128) {
    let matches = machine_canary_matches(requested, expected);
    assert(matches == (Some(expected) == requested)); // checks machine_canary_match_rule as machine_canary_match_rule with feature_values_client::check_canary in startup_boundary::machine_update_modes_enforce_the_exact_canary
    let first = machine_canary_matches(Some(1), 1);
    let other = machine_canary_matches(Some(2), 1);
    let malformed = machine_canary_matches(None, 1);
    assert(first && !other && !malformed);
}
}
