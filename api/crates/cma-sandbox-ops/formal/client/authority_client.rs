use cma_sandbox_ops::runtime_authority_rules::{
    exact_hydration_authority, exact_reserved_recovery, runtime_authority_fields_match,
    AuthorityField, RuntimeAuthority,
};
use vstd::prelude::*;

verus! {

pub fn check_runtime_authority_fields_rule() {
    let absent = [AuthorityField::Absent];
    let empty = [AuthorityField::Present, AuthorityField::Count(0)];
    let first = [AuthorityField::Number(2)];
    let second = [AuthorityField::Number(3)];
    let equal = runtime_authority_fields_match(&empty, &empty);
    let absence = runtime_authority_fields_match(&absent, &empty);
    let changed = runtime_authority_fields_match(&first, &second);
    assert(equal);
    assert(!absence);
    assert(!changed); // checks runtime_authority_fields_rule with authority_client::check_runtime_authority_fields_rule in runtime_authority_fields_rule
}

pub fn check_exact_hydration_authority_rule() {
    let absent = [AuthorityField::Absent];
    let present = [AuthorityField::Present];
    let current = RuntimeAuthority { status: "active", owner: "owner", runtime: None, home: &absent, high_water: 7 };
    let expected = RuntimeAuthority { status: "active", owner: "owner", runtime: None, home: &present, high_water: 7 };
    let refused = exact_hydration_authority(current, expected);
    assert(!refused); // checks exact_hydration_authority_rule with authority_client::check_exact_hydration_authority_rule in exact_hydration_authority_rule
    let expected = RuntimeAuthority { status: "active", owner: "owner", runtime: None, home: &absent, high_water: 7 };
    let admitted = exact_hydration_authority(current, expected);
    assert(admitted);
}

pub fn check_exact_reserved_recovery_rule() {
    let current = [AuthorityField::Number(3)];
    let original = [AuthorityField::Number(4)];
    let unchanged = exact_reserved_recovery(&current, &current, Some("image"), "image");
    let retargeted = exact_reserved_recovery(&current, &current, Some("new"), "image");
    let changed = exact_reserved_recovery(&current, &original, None, "image");
    assert(unchanged);
    assert(!retargeted);
    assert(!changed); // checks exact_reserved_recovery_rule with authority_client::check_exact_reserved_recovery_rule in exact_reserved_recovery_rule
}

}
