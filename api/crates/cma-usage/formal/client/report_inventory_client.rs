use cma_usage::report_inventory_rules::*;
use vstd::prelude::*;

verus! {

pub fn report_page_cannot_swap_a_member_scope_or_revisit_its_pinned_id() {
    let personal = report_inventory_page("owner", false, Some("foreign"), None, None);
    let admin = report_inventory_page("operator", true, Some("team"), None, Some("previous"));
    let same = report_inventory_page("owner", false, None, Some("sandbox"), Some("sandbox"));
    assert((personal matches Some(plan) && plan.owner == Some("owner") && plan.position is EntireScope && plan.limit == 200) // checks report_inventory_page_rule as report_inventory_page with report_inventory_client::report_page_cannot_swap_a_member_scope_or_revisit_its_pinned_id in report_inventory_boundary::inventory_page_keeps_the_actual_owner_and_excludes_the_pinned_cursor
        && (admin matches Some(plan) && plan.owner == Some("team")
            && (plan.position matches InventoryPosition::After(cursor) && cursor@ == "previous"@))
        && same.is_none());
}

pub fn only_an_owner_conflict_on_the_same_sandbox_refuses_inventory() {
    let foreign = report_inventory_conflict("sandbox", "owner", "sandbox", "foreign");
    let other = report_inventory_conflict("sandbox", "owner", "other", "foreign");
    let same = report_inventory_conflict("sandbox", "owner", "sandbox", "owner");
    assert(foreign && !other && !same); // checks report_inventory_conflict_rule as report_inventory_conflict with report_inventory_client::only_an_owner_conflict_on_the_same_sandbox_refuses_inventory in report_inventory_boundary::inventory_owner_and_observer_fence_preserve_actual_scope_and_revision
}

pub fn page_owner_conflict_includes_both_ends_and_ignores_other_sandboxes() {
    let live = ("sandbox", "live");
    let conflict_after_other = report_inventory_page_conflict(
        &[("other", "foreign"), ("sandbox", "old")], live,
    );
    let conflict_before_agreement = report_inventory_page_conflict(
        &[("sandbox", "old"), ("sandbox", "live")], live,
    );
    let clear = report_inventory_page_conflict(
        &[("other", "foreign"), ("sandbox", "live")], live,
    );
    let empty = report_inventory_page_conflict(&[], live);
    assert(conflict_after_other && conflict_before_agreement && !clear && !empty); // checks report_inventory_page_conflict_rule as report_inventory_page_conflict with report_inventory_client::page_owner_conflict_includes_both_ends_and_ignores_other_sandboxes in report_inventory_boundary::inventory_owner_and_observer_fence_preserve_actual_scope_and_revision
}

pub fn authoritative_live_sandbox_requires_the_retained_owner() {
    let same = report_inventory_owner("owner", "owner");
    let foreign = report_inventory_owner("owner", "foreign");
    assert(same && !foreign); // checks report_inventory_owner_rule as report_inventory_owner with report_inventory_client::authoritative_live_sandbox_requires_the_retained_owner in report_inventory_boundary::inventory_owner_and_observer_fence_preserve_actual_scope_and_revision
}

pub fn authority_fence_carries_the_original_sandbox_owner_and_revision() {
    let authority = report_inventory_authority("sandbox", "owner", 7);
    assert(authority.sandbox_id@ == "sandbox"@ && authority.owner@ == "owner"@ && authority.revision == 7); // checks report_inventory_authority_rule as report_inventory_authority with report_inventory_client::authority_fence_carries_the_original_sandbox_owner_and_revision in report_inventory_boundary::inventory_owner_and_observer_fence_preserve_actual_scope_and_revision
}

pub fn inventory_byte_match_respects_offset_and_fit() {
    let text = [b'c', b'o', b'd', b'e'];
    let needle = [b'o', b'd'];
    let hit = inventory_bytes_at(&text, 1, &needle);
    let offset = inventory_bytes_at(&text, 2, &needle);
    let overrun = inventory_bytes_at(&text, 3, &needle);
    assert(hit && !offset && !overrun); // checks inventory_bytes_at_rule as inventory_bytes_at with report_inventory_client::inventory_byte_match_respects_offset_and_fit in report_inventory_boundary::inventory_search_keeps_name_raw_opaque_and_two_ended_identity_matches
}

pub fn displayable_inventory_id_rejects_an_incomplete_payload() {
    let incomplete = inventory_displayable_id(&[b's', b'b', b'x', b'_', b'0', b'1']);
    let foreign = inventory_displayable_id(&[b'o', b't', b'h', b'e', b'r']);
    assert(!incomplete && !foreign); // checks inventory_displayable_id_rule as inventory_displayable_id with report_inventory_client::displayable_inventory_id_rejects_an_incomplete_payload in report_inventory_boundary::inventory_search_keeps_name_raw_opaque_and_two_ended_identity_matches
}

pub fn report_inventory_search_accepts_exact_name_and_raw_identity_prefixes() {
    let name = report_inventory_search(&[b'i', b'd'], &[b'l', b'a', b'b'], &[b'l', b'a']);
    let id = report_inventory_search(&[b'i', b'd'], &[b'l', b'a', b'b'], &[b'i', b'd']);
    let missing = report_inventory_search(&[b'i', b'd'], &[b'l', b'a', b'b'], &[b'x']);
    assert(name && id && !missing); // checks report_inventory_search_rule as report_inventory_search with report_inventory_client::report_inventory_search_accepts_exact_name_and_raw_identity_prefixes in report_inventory_boundary::inventory_search_keeps_name_raw_opaque_and_two_ended_identity_matches
}

pub fn report_inventory_status_is_optional_and_only_matches_rendered_live_status() {
    let empty = report_inventory_status_filter(None, &[]);
    let active = report_inventory_status_filter(Some("active"), &[None, Some("active")]);
    let unavailable = report_inventory_status_filter(None, &[Some("active")]);
    assert(empty && active && !unavailable); // checks report_inventory_status_filter_rule as report_inventory_status_filter with report_inventory_client::report_inventory_status_is_optional_and_only_matches_rendered_live_status in report_inventory_boundary::inventory_filters_keep_unavailable_status_and_live_runtime_distinct
}

pub fn runtime_filter_prefers_the_current_version_and_checks_owner() {
    let denied = report_inventory_runtime("owner", Some("current"), Some(InventoryRuntime {
        owner: "foreign", current: Some("current"), suspended: None,
    }));
    let stale = report_inventory_runtime("owner", Some("old"), Some(InventoryRuntime {
        owner: "owner", current: Some("current"), suspended: Some("old"),
    }));
    let resumed = report_inventory_runtime("owner", Some("old"), Some(InventoryRuntime {
        owner: "owner", current: None, suspended: Some("old"),
    }));
    let absent = report_inventory_runtime("owner", None, None);
    assert(!denied && !stale && resumed && absent); // checks report_inventory_runtime_rule as report_inventory_runtime with report_inventory_client::runtime_filter_prefers_the_current_version_and_checks_owner in report_inventory_boundary::inventory_filters_keep_unavailable_status_and_live_runtime_distinct
}

pub fn inventory_requires_every_present_filter_and_admits_empty_filters() {
    let id = [b'i', b'd'];
    let name = [b'l', b'a', b'b'];
    let prefix = [b'l', b'a'];
    let missing = [b'm', b'i', b's', b's'];
    let all = report_inventory_filters(None, &[], "owner",
        Some("v1"), Some(InventoryRuntime { owner: "owner", current: Some("v1"), suspended: None }),
        &id, &name, &prefix);
    let wrong_runtime = report_inventory_filters(None, &[], "owner",
        Some("v1"), Some(InventoryRuntime { owner: "foreign", current: Some("v1"), suspended: None }),
        &id, &name, &prefix);
    let wrong_status = report_inventory_filters(None, &[Some("active")], "owner",
        None, None, &id, &name, &prefix);
    let wrong_search = report_inventory_filters(None, &[], "owner",
        None, None, &id, &name, &missing);
    let empty = report_inventory_filters(None, &[], "owner", None, None, &id, &name, &[]);
    assert(all && !wrong_runtime && !wrong_status && !wrong_search && empty); // checks report_inventory_filters_rule as report_inventory_filters with report_inventory_client::inventory_requires_every_present_filter_and_admits_empty_filters in report_inventory_boundary::inventory_filters_keep_unavailable_status_and_live_runtime_distinct
}

pub fn observer_page_preserves_retained_home_fields_and_limit() {
    let page = report_observation_page(Some("prior"));
    assert(page.after == Some("prior") && page.receipt@ == "record.lifecycle.home.receipt"@ // checks report_observation_page_rule as report_observation_page with report_inventory_client::observer_page_preserves_retained_home_fields_and_limit in report_inventory_boundary::inventory_owner_and_observer_fence_preserve_actual_scope_and_revision
        && page.released@ == "record.lifecycle.home.released"@ && page.limit == 200);
}

}
