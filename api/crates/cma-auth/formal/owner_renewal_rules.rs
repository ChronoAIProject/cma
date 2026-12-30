#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

#[path = "../src/auth/owner_renewal_rules.rs"]
mod owner_renewal_rules;

use owner_renewal_rules::{
    approval_bearer_expired, may_renew_approved_scope, renewal_scope_covers,
};
use vstd::prelude::*;

verus! {

fn client(approved: i64, active: bool, disabled: Option<i64>, grant: Option<u64>) {
    let allowed = may_renew_approved_scope(approved, active, disabled, grant);
    assert(!active || grant.is_none() || disabled == Some(approved) ==> !allowed);
    let covered = may_renew_approved_scope(100, true, None, Some(100));
    let disabled = may_renew_approved_scope(100, false, None, Some(99));
    let withdrawn = may_renew_approved_scope(100, true, None, None);
    let new_grant = may_renew_approved_scope(100, true, None, Some(101));
    assert(covered && !disabled && !withdrawn && !new_grant);
    let boundary = approval_bearer_expired(100, 100);
    let passed = approval_bearer_expired(100, 101);
    assert(!boundary && passed);
}

fn coverage_client(required: &[String], allowed: &[String]) {
    let universal = renewal_scope_covers(true, required, allowed);
    assert(universal);
    let checked = renewal_scope_covers(false, required, allowed);
    assert(checked ==> forall |i: int| 0 <= i < required@.len() ==> exists |j: int|
        0 <= j < allowed@.len() && (#[trigger] allowed@[j])@ == (#[trigger] required@[i])@);
    if allowed@.len() == 0 && required@.len() > 0 {
        assert(!exists |j: int| 0 <= j < allowed@.len() && (#[trigger] allowed@[j])@ == required@[0]@);
        assert(!checked);
    }
}

fn main() {}

}
