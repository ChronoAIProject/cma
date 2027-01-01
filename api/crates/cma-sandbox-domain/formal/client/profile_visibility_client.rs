use cma_sandbox_domain::profiles::ProfileVisibility;
use vstd::prelude::*;

verus! {

pub fn check_profile_visibility_tag(visibility: ProfileVisibility) {
    let tag = visibility.as_str();
    let ghost literal = if visibility is Public { "public"@ } else { "private"@ };
    assert(tag@ == literal); // checks profile_visibility_tag with profile_visibility_client::check_profile_visibility_tag in profile_snapshot_boundary::profile_visibility_preserves_literal_tags
}

}
