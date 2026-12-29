use cma_kit_mongo::index_plan::rules::{index_stage, is_index_direction, is_public_label, needs_label_separator, Stage};

verus! {

pub fn check_index_stage() {
    let absent = index_stage(None);
    let leaf = index_stage(Some("EXPRESS_IXSCAN"));
    let branch = index_stage(Some("SHARD_MERGE"));
    let sort = index_stage(Some("SORT"));
    assert((absent, leaf, branch, sort) == (Stage::Children, Stage::Index, Stage::Children, Stage::Refuse)); // checks index_stage_rule with check_index_stage in index_plan::index_topology_requires_every_branch_to_use_the_expected_index
}

pub fn check_index_direction(direction: i64) {
    let result = is_index_direction(direction);
    assert(result == (direction == 1 || direction == -1)); // checks index_direction_rule with check_index_direction in index_plan::public_explain_projection_omits_unreviewed_values
}

pub fn check_public_label() {
    let allowed = [65u8, 95, 57, 48];
    let denied = [108u8];
    let valid = is_public_label(&allowed);
    let invalid = is_public_label(&denied);
    assert(allowed@ =~= seq![65u8, 95u8, 57u8, 48u8]);
    assert(denied@ =~= seq![108u8]);
    assert(valid && !invalid); // checks public_label_rule with check_public_label in index_plan::public_explain_projection_omits_unreviewed_values
}

pub fn check_label_separator(character: char) {
    let result = needs_label_separator(character);
    assert(result == ('A' <= character <= 'Z')); // checks label_separator_rule with check_label_separator in index_plan::public_explain_projection_omits_unreviewed_values
}

}
