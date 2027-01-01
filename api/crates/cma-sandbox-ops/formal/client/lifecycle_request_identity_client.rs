use cma_sandbox_ops::lifecycle_request_identity_rules::{
    lifecycle_connection_request_id, lifecycle_image_request_id, lifecycle_skill_roster,
    LifecycleSkillRequest,
};
use vstd::prelude::*;
use vstd::string::{is_ascii_spec_bytes, StringSliceAdditionalSpecFns};

verus! {

proof fn ascii_cases()
    ensures "a".spec_bytes() == seq![97u8], "a"@ == seq!['a'],
        "".spec_bytes().len() == 0, ""@.len() == 0,
{
    reveal_strlit("a");
    reveal_strlit("");
    assert("a"@ =~= seq!['a']);
    assert(""@ =~= Seq::<char>::empty());
    is_ascii_spec_bytes("a");
    is_ascii_spec_bytes("");
    assert("a".spec_bytes() =~= seq![97u8]);
}

pub fn check_lifecycle_skill_roster_rule() {
    proof { ascii_cases(); }
    let good = [
        LifecycleSkillRequest { id: "a", version: Some("explicit") },
        LifecycleSkillRequest { id: "a", version: None },
    ];
    let bad = [good[0], LifecycleSkillRequest { id: "", version: Some("recorded") }];
    let selected = lifecycle_skill_roster(&good);
    let refused = lifecycle_skill_roster(&bad);
    let empty = lifecycle_skill_roster(&[]);
    assert(selected.is_some() && selected.unwrap()@ == good@ && refused.is_none() && empty.is_some() && empty.unwrap()@.len() == 0); // checks lifecycle_skill_roster_rule with lifecycle_request_identity_client::check_lifecycle_skill_roster_rule in lifecycle_validation::skill_roster_keeps_the_original_versions_and_checks_later_entries
}

pub fn check_lifecycle_image_request_id_rule() {
    proof { ascii_cases(); }
    let absent = lifecycle_image_request_id(None);
    let valid = lifecycle_image_request_id(Some("a"));
    let empty = lifecycle_image_request_id(Some(""));
    assert(absent && valid && !empty); // checks lifecycle_image_request_id_rule with lifecycle_request_identity_client::check_lifecycle_image_request_id_rule in lifecycle_validation::optional_ids_keep_absence_and_reject_empty_or_invalid_input
}

pub fn check_lifecycle_connection_request_id_rule() {
    let valid = [b'a', b'_', b'1'];
    let invalid = [b'.'];
    let absent = lifecycle_connection_request_id(None);
    let admitted = lifecycle_connection_request_id(Some(&valid));
    let rejected = lifecycle_connection_request_id(Some(&invalid));
    assert(absent && admitted && !rejected); // checks lifecycle_connection_request_id_rule with lifecycle_request_identity_client::check_lifecycle_connection_request_id_rule in lifecycle_validation::optional_ids_keep_absence_and_reject_empty_or_invalid_input
}

}
