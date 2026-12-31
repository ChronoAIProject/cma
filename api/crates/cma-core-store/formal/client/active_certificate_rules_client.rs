use cma_core_store::agent_log_segments::active_proof::rules::{
    certificate_digest_matches, certificate_header_is_valid, signed_agent_revision,
};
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

pub fn signed_revision_refuses_the_first_unrepresentable_value() {
    let zero = signed_agent_revision(0);
    let exact = signed_agent_revision(9_223_372_036_854_775_807);
    let overflow = signed_agent_revision(9_223_372_036_854_775_808);
    assert(zero == Some(0) && exact == Some(i64::MAX) && overflow.is_none()); // checks active_certificate_revision_rule with signed_revision_refuses_the_first_unrepresentable_value in active_certificate_rules::signed_revision_refuses_the_first_unrepresentable_value
}

pub fn active_certificate_requires_the_original_digest_tag_and_bytes() {
    let expected = [7u8, 11u8];
    let different = [7u8, 12u8];
    let exact = certificate_digest_matches(true, &expected, &expected);
    let changed = certificate_digest_matches(true, &different, &expected);
    let other_tag = certificate_digest_matches(false, &expected, &expected);
    assert(exact && !changed && !other_tag); // checks active_certificate_digest_rule with active_certificate_requires_the_original_digest_tag_and_bytes in active_certificate_rules::active_certificate_requires_the_original_digest_tag_and_bytes
}

}
