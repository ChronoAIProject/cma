use cma_sandbox_adapter::hosted_retained_json_policy::*;
use vstd::prelude::*;

verus! {

pub fn payload_bound() {
    let max = retained_json_payload_allowed(4_194_304);
    let excess = retained_json_payload_allowed(4_194_305);
    assert(max && !excess); // checks retained_json_payload_rule with retained_json_policy::payload_bound in retained_json_policy::original_limits_and_overflow
}

pub fn scratch_bound() {
    let small = retained_json_scratch(11);
    let overflow = retained_json_scratch(usize::MAX);
    assert(small == Some(1057) && overflow is None); // checks retained_json_scratch_rule with retained_json_policy::scratch_bound in retained_json_policy::original_limits_and_overflow
}

pub fn string_bound() {
    let small = retained_json_string(11);
    let overflow = retained_json_string(usize::MAX);
    assert(small == Some(1046) && overflow is None); // checks retained_json_string_rule with retained_json_policy::string_bound in retained_json_policy::original_limits_and_overflow
}

pub fn tree_bound() {
    let size = retained_json_tree(11, 3);
    let bytes_overflow = retained_json_tree(usize::MAX, 0);
    let nodes_overflow = retained_json_tree(0, usize::MAX);
    assert(size == Some(4118) && bytes_overflow is None && nodes_overflow is None); // checks retained_json_tree_rule with retained_json_policy::tree_bound in retained_json_policy::original_limits_and_overflow
}

pub fn node_bound() {
    let small = retained_json_nodes(3);
    let overflow = retained_json_nodes(usize::MAX);
    assert(small == Some(3072) && overflow is None); // checks retained_json_nodes_rule with retained_json_policy::node_bound in retained_json_policy::original_limits_and_overflow
}

pub fn committed_owner() {
    let held = retained_json_shareable(false);
    let legacy = retained_json_shareable(true);
    assert(held && !legacy); // checks retained_json_sharing_rule with retained_json_policy::committed_owner in retained_json_policy::only_owned_json_shares
}

pub fn visible<T>(selected: bool, root: &T, field: Option<&T>, null: &T) {
    let actual = retained_json_visible(selected,root,field,null);
    let full = retained_json_visible(false,root,field,null);
    let missing = retained_json_visible(true,root,None,null);
    let present = retained_json_visible(true,root,Some(root),null);
    assert(actual == (if selected { if field is Some { field->Some_0 } else { null } } else { root }) && full == root && missing == null && present == root); // checks retained_json_visible_rule with retained_json_policy::visible in retained_json_policy::actual_root_or_result_projection
}


pub fn preparation(storage: Option<u64>) {
    let actual = retained_json_preparation(storage);
    let held = retained_json_preparation(Some(7u64));
    let absent = retained_json_preparation(None::<u64>);
    assert((match storage { Some(reservation) => actual == JsonPreparation::Admitted(reservation), None => actual is Legacy }) && held == JsonPreparation::Admitted(7u64) && absent is Legacy); // checks retained_json_preparation_rule with retained_json_policy::preparation in retained_json_policy::preparation_keeps_the_original_reserved_owner
}

}
