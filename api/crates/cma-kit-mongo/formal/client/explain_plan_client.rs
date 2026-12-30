use cma_kit_mongo::{
    direction_allowed, field_allowed, index_name_matches, label_allowed, leaf_verified, stage_kind,
};

verus! {

pub fn check_explain_stage() {
    let indexes: &[&str] = &["IXSCAN"];
    let branches: &[&str] = &["IXSCAN", "FETCH"];
    proof {
        reveal_strlit("IXSCAN");
        reveal_strlit("FETCH");
        reveal_strlit("SORT");
    }
    assert(indexes@.len() == 1 && indexes@[0]@ == "IXSCAN"@);
    assert(branches@.len() == 2 && branches@[0]@ == "IXSCAN"@ && branches@[1]@ == "FETCH"@);
    let index = stage_kind(Some("IXSCAN"), indexes, branches);
    let branch = stage_kind(Some("FETCH"), indexes, branches);
    let absent = stage_kind(None, indexes, branches);
    let denied = stage_kind(Some("SORT"), indexes, branches);
    assert(index is Index && branch is Branch && absent is Branch && denied is Unsupported); // checks stage_kind_rule as explain-stage with check_explain_stage in explain_plan::verification_requires_every_recognized_branch
}

pub fn check_explain_leaf() {
    let good = leaf_verified(true, false);
    let wrong = leaf_verified(false, false);
    let child = leaf_verified(true, true);
    assert(good && !wrong && !child); // checks leaf_verified_rule as explain-leaf with check_explain_leaf in explain_plan::verification_requires_every_recognized_branch
}

pub fn check_explain_index() {
    proof { reveal_strlit("expected"); reveal_strlit("other"); }
    let exact = index_name_matches(Some("expected"), "expected");
    let drift = index_name_matches(Some("other"), "expected");
    let missing = index_name_matches(None, "expected");
    assert(exact && !drift && !missing); // checks index_name_rule as explain-index with check_explain_index in explain_plan::verification_requires_every_recognized_branch
}

pub fn check_explain_field() {
    proof { reveal_strlit("k"); reveal_strlit("K"); }
    let fields: &[&str] = &["k"];
    assert(fields@.len() == 1 && fields@[0]@ == "k"@);
    let allowed = field_allowed(fields, "k");
    let denied = field_allowed(fields, "K");
    assert(allowed && !denied); // checks field_allowed_rule as explain-field with check_explain_field in explain_plan::projection_preserves_only_public_plan_fields
}

pub fn check_explain_direction() {
    let forward = direction_allowed(1);
    let reverse = direction_allowed(-1);
    let zero = direction_allowed(0);
    let far = direction_allowed(2);
    assert(forward && reverse && !zero && !far); // checks direction_allowed_rule as explain-direction with check_explain_direction in explain_plan::projection_preserves_only_public_plan_fields
}

pub fn check_explain_label() {
    let valid: &[u8] = &[65u8, 48u8, 95u8];
    let invalid: &[u8] = &[97u8];
    assert(valid@.len() == 3 && valid@[0] == 65 && valid@[1] == 48 && valid@[2] == 95);
    assert(invalid@.len() == 1 && invalid@[0] == 97);
    let exposed = label_allowed(valid);
    let redacted = label_allowed(invalid);
    assert(exposed && !redacted); // checks label_allowed_rule as explain-label with check_explain_label in explain_plan::projection_preserves_only_public_plan_fields
}

}
