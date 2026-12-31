use cma_core_store::workspace_directory_tombstones::rules::*;
use vstd::prelude::*;

verus! {
    pub fn parent_cannot_be_retired_or_a_different_revision() {
        let exact = tombstone_parent_matches(
            TombstoneParentFacts { owner: "owner", revision: 7, status: "active" },
            TombstoneParentFacts { owner: "owner", revision: 7, status: "active" },
        );
        let stale = tombstone_parent_matches(
            TombstoneParentFacts { owner: "owner", revision: 7, status: "active" },
            TombstoneParentFacts { owner: "owner", revision: 6, status: "active" },
        );
        let retired = tombstone_parent_matches(TombstoneParentFacts { owner: "owner", revision: 7, status: "retired" }, TombstoneParentFacts { owner: "owner", revision: 7, status: "retired" });
        assert(exact && !stale && !retired); // checks tombstone_parent_rule as directory-tombstone-parent with workspace_directory_tombstones_client::parent_cannot_be_retired_or_a_different_revision in workspace_directory_tombstones::tombstone_text_preserves_home_and_component_rules
    }

    pub fn home_identity_is_exact(expected: &str, observed: &str) {
        let exact = tombstone_home_matches(expected, observed);
        let same = tombstone_home_matches("retained-home", "retained-home");
        let foreign = tombstone_home_matches("retained-home", "other-home");
        assert((exact <==> observed@ == expected@) && same && !foreign); // checks tombstone_home_rule as directory-tombstone-home with workspace_directory_tombstones_client::home_identity_is_exact in workspace_directory_tombstones::tombstone_text_preserves_home_and_component_rules
    }

    pub fn original_control_ranges_are_inclusive() {
        let low = tombstone_is_control(31);
        let space = tombstone_is_control(32);
        let delete = tombstone_is_control(127);
        let c1 = tombstone_is_control(159);
        let nbsp = tombstone_is_control(160);
        assert(low && !space && delete && c1 && !nbsp); // checks tombstone_control_rule as directory-tombstone-control with workspace_directory_tombstones_client::original_control_ranges_are_inclusive in workspace_directory_tombstones::tombstone_text_preserves_home_and_component_rules
    }

    pub fn literal_dot_components_never_name_a_tombstone(component: &str) {
        proof { reveal_strlit(""); reveal_strlit("."); reveal_strlit(".."); reveal_strlit(".project"); }
        let named = tombstone_component_allowed(component);
        let empty = tombstone_component_allowed("");
        let dot = tombstone_component_allowed(".");
        let parent = tombstone_component_allowed("..");
        let normal = tombstone_component_allowed(".project");
        assert((named ==> component@.len() > 0 && component@ != "."@ && component@ != ".."@) && !empty && !dot && !parent && normal); // checks tombstone_component_rule as directory-tombstone-component with workspace_directory_tombstones_client::literal_dot_components_never_name_a_tombstone in workspace_directory_tombstones::tombstone_text_preserves_home_and_component_rules
    }
}
