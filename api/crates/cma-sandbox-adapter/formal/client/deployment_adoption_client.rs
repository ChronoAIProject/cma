use cma_sandbox_adapter::deployment_adoption_policy::adopted_image_matches;
use vstd::prelude::*;

verus! {

pub fn check_adopted_image_matches() {
    let unpinned = adopted_image_matches(None, "fixture");
    let confirmed = adopted_image_matches(Some("fixture"), "fixture");
    let changed = adopted_image_matches(Some("fixture"), "replacement");
    let empty = adopted_image_matches(Some(""), "fixture");
    assert(unpinned && confirmed && !changed && !empty); // checks adopted_image_matches_rule with deployment_adoption_client::check_adopted_image_matches in hosted::deployment_bridge::tests::adoption_render_preserves_expected_image_identity
}

}
