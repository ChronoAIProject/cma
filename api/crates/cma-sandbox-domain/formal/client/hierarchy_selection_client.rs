use cma_sandbox_domain::sandbox::hierarchy_selection::{
    count_hierarchy_child, hierarchy_owner_row_matches, hierarchy_status_matches,
};
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;

verus! {

pub fn check_hierarchy_count(parent: &str, selected: &str, count: u64) {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let child = count_hierarchy_child("a", "a", 2);
    let foreign = count_hierarchy_child("a", "b", 2);
    assert(child == 3 && foreign == 2); // checks hierarchy_count_rule with hierarchy_selection_client::check_hierarchy_count in store_cases::hierarchy_scope_filters_before_reading_child_counts
    let full = count_hierarchy_child("a", "a", u64::MAX);
    assert(full == u64::MAX);
    let result = count_hierarchy_child(parent, selected, count);
    assert(parent@ != selected@ ==> result == count);
    assert(parent@ == selected@ && count < u64::MAX ==> result as int == count as int + 1);
    assert(count == u64::MAX ==> result == u64::MAX);
}

pub fn check_hierarchy_status(status: SandboxStatus, filter: Option<SandboxStatus>, hidden: bool) {
    let historical = hierarchy_status_matches(SandboxStatus::Retired, None, false);
    let excluded = hierarchy_status_matches(SandboxStatus::Retired, Some(SandboxStatus::Retired), true);
    assert(historical && !excluded); // checks hierarchy_status_rule with hierarchy_selection_client::check_hierarchy_status in store_cases::hierarchy_scope_filters_before_reading_child_counts
    let retiring = hierarchy_status_matches(SandboxStatus::Retiring, None, true);
    let different = hierarchy_status_matches(SandboxStatus::Paused, Some(SandboxStatus::Active), false);
    assert(retiring && !different);
    let result = hierarchy_status_matches(status, filter, hidden);
    assert(result <==> (!hidden || !(status is Retired)) && (filter is None || filter->0 == status));
}

pub fn check_hierarchy_owner(
    owner: &str, subject: &str, status: SandboxStatus, filter: Option<SandboxStatus>, hidden: bool,
) {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let same = hierarchy_owner_row_matches("a", "a", SandboxStatus::Active, None, false);
    let other = hierarchy_owner_row_matches("a", "b", SandboxStatus::Active, None, false);
    assert(same && !other); // checks hierarchy_owner_row_rule with hierarchy_selection_client::check_hierarchy_owner in store_cases::hierarchy_scope_filters_before_reading_child_counts
    let result = hierarchy_owner_row_matches(owner, subject, status, filter, hidden);
    assert(result ==> owner@ == subject@);
    assert(result ==> filter is Some ==> status == filter->0);
    assert(result && hidden ==> !(status is Retired));
}

}
