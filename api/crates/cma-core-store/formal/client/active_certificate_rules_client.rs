use cma_core_store::agent_log_segments::active_proof::rules::certificate_header_is_valid;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn certificate_header_rejects_wrong_owner_or_leaf_width() {
    proof {
        reveal_strlit("agent");
        reveal_strlit("other");
    }
    let exact = certificate_header_is_valid("agent", "agent", 1, true, 64, 2, 1);
    let different_agent = certificate_header_is_valid("agent", "other", 1, true, 64, 2, 1);
    let revised_format = certificate_header_is_valid("agent", "agent", 2, true, 64, 2, 1);
    let non_generic = certificate_header_is_valid("agent", "agent", 1, false, 64, 2, 1);
    let short_leaves = certificate_header_is_valid("agent", "agent", 1, true, 63, 2, 1);
    let zero_revision = certificate_header_is_valid("agent", "agent", 1, true, 64, 2, 0);
    assert(exact && !different_agent && !revised_format && !non_generic && !short_leaves && !zero_revision); // checks certificate_header_matches with active_certificate_rules_client::certificate_header_rejects_wrong_owner_or_leaf_width in agent_log_capture_rules::certificate_header_ties_width_and_revision_to_the_agent
}

}
