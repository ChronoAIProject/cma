use cma_core_store::retained_provider_readback::revive_forward_replay::revive_forward_replay_matches;
use vstd::prelude::*;

verus! {

pub fn forward_replay_binds_both_digests(
    stored: (Option<&str>, Option<&str>),
    expected: (&str, &str),
) {
    let actual = revive_forward_replay_matches(stored, expected);
    let ghost dispatch = stored.0 matches Some(value) && value@ == expected.0@;
    let ghost receipt = stored.1 matches Some(value) && value@ == expected.1@;
    assert(actual == (dispatch && receipt)); // checks revive_forward_replay_matches_rule with revive_forward_replay_client::forward_replay_binds_both_digests in revive_forward_replay::the_forward_replay_needs_both_scalar_digests
}

}
