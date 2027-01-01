use cma::store::account_erasure::profile_discovery_rules::{
    profile_capacity_subject, profile_charge, profile_external_roots, profile_maximum_growth,
    profile_page, profile_page_cursor, profile_page_growth, profile_projection,
    profile_sandbox_scope, profile_sources, ProfileBudget, ProfileCharge, ProfilePage,
    ProfilePageCursor, ProfilePageSize,
};
use vstd::prelude::*;

verus! {

fn profile_page_reads_the_last_configured_source_and_stops_at_the_end() {
    let last = profile_page(17, false, 9);
    let end = profile_page(18, false, 9);
    let extended = profile_page(18, false, 10);
    let invalid = profile_page(19, true, 9);
    assert(last == ProfilePage::External(8) && end is Finish && extended == ProfilePage::External(9) && invalid is Invalid); // checks profile_page_rule with profile_page_reads_the_last_configured_source_and_stops_at_the_end in store::account_erasure::profile_refs::discovery::profile_query_uses_the_owner_hint_and_the_actual_bson_page_key
}

fn profile_cursor_keeps_opaque_last_key_and_advances_one_short_owner() {
    let full = profile_page_cursor(2, 0, 2, 500, 9, Some(37u64));
    let short = profile_page_cursor(2, 0, 2, 499, 9, Some(37u64));
    assert(full == ProfilePageCursor::Continue(Some(37)) && short == (ProfilePageCursor::Advance { source: 2, owner_index: 1 })); // checks profile_page_cursor_rule with profile_cursor_keeps_opaque_last_key_and_advances_one_short_owner in store::account_erasure::profile_refs::discovery::profile_query_uses_the_owner_hint_and_the_actual_bson_page_key
}

fn profile_charges_every_child_and_the_owned_revision() {
    let boundary = profile_charge(99_998, ProfileBudget::Links(1));
    let over = profile_charge(99_998, ProfileBudget::Links(2));
    let ghost charged_all = over matches ProfileCharge::Exhausted { class, limit, recorded }
        && class@ == "Profile revision links"@ && limit == 100_000 && recorded == 100_001;
    assert(boundary == ProfileCharge::Continue(100_000) && charged_all); // checks profile_charge_rule with profile_charges_every_child_and_the_owned_revision in store::account_erasure::profile_refs::discovery::profile_survivors_keep_organization_roots_and_charge_the_full_link_count
}

fn profile_projection_keeps_both_revisions_and_the_bson_paging_key() {
    let revision = profile_projection(ProfilePage::Revision("agent_profile_revisions"));
    let owned = profile_projection(ProfilePage::Owner("agent_profiles", 2));
    let ghost owner = owned.owner_field matches Some(field) && field@ == "owner"@;
    let ghost stored_revision = revision.fields@[2] matches Some(field) && field@ == "revision"@;
    let ghost nested_revision = revision.fields@[4] matches Some(field) && field@ == "record.revision"@;
    assert(owner && stored_revision && nested_revision && owned.id_field@ == "_id"@ && revision.limit == 500); // checks profile_projection_rule with profile_projection_keeps_both_revisions_and_the_bson_paging_key in store::account_erasure::profile_refs::discovery::profile_query_uses_the_owner_hint_and_the_actual_bson_page_key
}

fn only_the_sandbox_descendant_collections_read_the_sandbox_scope() {
    let agent = profile_sandbox_scope("agents");
    let platform = profile_sandbox_scope("platform_settings");
    let ghost actual_path = agent matches Some(path) && path@ == "sandbox_id"@;
    assert(actual_path && platform.is_none()); // checks profile_sandbox_scope_rule with only_the_sandbox_descendant_collections_read_the_sandbox_scope in store::account_erasure::profile_refs::discovery::profile_survivors_keep_organization_roots_and_charge_the_full_link_count
}

fn organization_protection_overrides_a_matching_personal_owner() {
    let own_only = profile_external_roots(Some(("owner", "owner")), None, None);
    let from_sandbox = profile_external_roots(Some(("owner", "owner")), None, Some(("org", "org")));
    let foreign = profile_external_roots(Some(("stranger", "owner")), None, None);
    assert(!own_only && from_sandbox && foreign); // checks profile_external_roots_rule with organization_protection_overrides_a_matching_personal_owner in store::account_erasure::profile_refs::discovery::profile_survivors_keep_organization_roots_and_charge_the_full_link_count
}


fn profile_sources_preserve_the_last_worker_pin_and_settings_tail() {
    let rows = profile_sources();
    assert(rows@.len() == 9 && rows@[7].2@[5]@ == "record.profiles.agent"@ && rows@[8].0@ == "platform_settings"@ && rows@[8].1 is None); // checks profile_sources_rule with profile_sources_preserve_the_last_worker_pin_and_settings_tail in store::account_erasure::profile_refs::discovery::profile_query_uses_the_owner_hint_and_the_actual_bson_page_key
}

fn profile_page_capacity_uses_the_last_maximum_positive_growth() {
    let tied = [
        ProfilePageSize { subject: "a", before: 3, after: 8 },
        ProfilePageSize { subject: "b", before: 0, after: 5 },
        ProfilePageSize { subject: "c", before: usize::MAX, after: 9 },
    ];
    let larger_first = [
        ProfilePageSize { subject: "a", before: 3, after: usize::MAX },
        ProfilePageSize { subject: "b", before: 0, after: 1 },
    ];
    let no_growth = [ProfilePageSize { subject: "c", before: usize::MAX, after: 9 }];
    proof! {
        assert(tied@.len() == 3 && larger_first@.len() == 2 && no_growth@.len() == 1);
        assert(profile_page_growth(tied@[0]) == 5 && profile_page_growth(tied@[1]) == 5
            && profile_page_growth(tied@[2]) == 0);
        assert(profile_page_growth(larger_first@[0]) == usize::MAX as int - 3
            && profile_page_growth(larger_first@[1]) == 1);
        assert(profile_page_growth(no_growth@[0]) == 0);
        assert(tied@[1].subject@ == "b"@ && larger_first@[0].subject@ == "a"@);
        assert forall |i: int| #[trigger] profile_maximum_growth(tied@, i) implies i == 0 || i == 1 by {
            assert(i == 0 || i == 1 || i == 2);
        }
        assert forall |i: int| #[trigger] profile_maximum_growth(larger_first@, i) implies i == 0 by {
            assert(i == 0 || i == 1);
            assert(profile_page_growth(larger_first@[0]) <= profile_page_growth(larger_first@[i]));
        }
        assert forall |i: int| !#[trigger] profile_maximum_growth(no_growth@, i) by {
            if 0 <= i < no_growth@.len() {
                assert(i == 0);
            }
        }
    }
    let tie = profile_capacity_subject(&tied);
    let larger = profile_capacity_subject(&larger_first);
    let no_owner = profile_capacity_subject(&no_growth);
    let empty = profile_capacity_subject(&[]);
    let ghost last_equal = tie matches Some(subject) && subject@ == "b"@;
    let ghost earlier_greater = larger matches Some(subject) && subject@ == "a"@;
    assert(last_equal && earlier_greater && no_owner.is_none() && empty.is_none()); // checks profile_capacity_subject_rule with profile_page_capacity_uses_the_last_maximum_positive_growth in store::account_erasure::profile_refs::profile_page_attributes_the_largest_growth_and_keeps_the_last_equal_owner
}

}
