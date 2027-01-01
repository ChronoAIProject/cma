use cma_core_store::owner_hierarchy::rules::*;
use vstd::prelude::*;

verus! {
    pub fn a_page_keeps_every_supplied_condition(status: &str, after: &str) {
        let open = page_conditions(None, false, None);
        let narrowed = page_conditions(Some(status), true, Some(after));
        assert(open.status is None && !open.skips_retired && open.after is None && narrowed.status == Some(status) && narrowed.skips_retired && narrowed.after == Some(after)); // checks page_conditions_rule as owner-hierarchy-conditions with owner_hierarchy_client::a_page_keeps_every_supplied_condition in owner_hierarchy::hierarchy_rules_keep_the_policy_and_archive_checks
    }

    pub fn only_a_personal_row_is_delivered(policies: usize) {
        let open = inventory_policy_refusal(0, None);
        let person = inventory_policy_refusal(policies, Some(PolicyOwner::Person));
        let organization = inventory_policy_refusal(1, Some(PolicyOwner::Organization));
        let malformed = inventory_policy_refusal(1, Some(PolicyOwner::Malformed));
        let unreadable = inventory_policy_refusal(1, Some(PolicyOwner::Unreadable));
        assert(open is None && (person is None <==> policies <= 1) && (policies == 2 ==> person == Some(PolicyRefusal::Duplicate)) && organization == Some(PolicyRefusal::Organization) && malformed == Some(PolicyRefusal::Malformed) && unreadable == Some(PolicyRefusal::Unreadable)); // checks inventory_policy_rule as owner-hierarchy-policy with owner_hierarchy_client::only_a_personal_row_is_delivered in owner_hierarchy::hierarchy_rules_keep_the_policy_and_archive_checks
    }

    pub fn another_object_or_digest_is_not_delivered(completed: ArchiveIdentity<'_>, other: &str) {
        let same = archive_is_the_completed_snapshot(completed, completed);
        let moved = archive_is_the_completed_snapshot(completed, ArchiveIdentity { object_reference: other, ..completed });
        let changed = archive_is_the_completed_snapshot(completed, ArchiveIdentity { sha256: other, ..completed });
        assert(same && (moved <==> other@ == completed.object_reference@) && (changed <==> other@ == completed.sha256@)); // checks owner_archive_identity_rule as owner-hierarchy-archive with owner_hierarchy_client::another_object_or_digest_is_not_delivered in owner_hierarchy::hierarchy_rules_keep_the_policy_and_archive_checks
    }
}
