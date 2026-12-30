use cma_trigger::nyxid::github::inventory_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_github_catalog_index() {
    let slug = "github";
    let duplicate = [slug,slug];
    assert forall|i:int| 0 <= i < 2 implies !(#[trigger] github_catalog_single(slug,duplicate@,2,i)) by {
        if i == 0 { assert(duplicate@[1]@ == slug@); }
        else { assert(duplicate@[0]@ == slug@); }
    }
    let rejected = github_catalog_index(slug,&duplicate);
    assert(rejected is None); // checks github_catalog_result with check_github_catalog_index in github_inventory_binding_refuses_foreign_and_duplicate_rows
    let one = [slug];
    assert(github_catalog_single(slug,one@,1,0));
    let selected = github_catalog_index(slug,&one);
    assert(selected == Some(0));
}

pub fn check_github_detail_binding() {
    assert("foreign"@ != "catalog"@) by(compute);
    let wrong = github_detail_binding(("id","slug","catalog"),("id","slug",Some("foreign")),true,None);
    assert(!wrong); // checks github_detail_result with check_github_detail_binding in github_detail_read_checks_bound_identity_and_status
    let right = github_detail_binding(("id","slug","catalog"),("id","slug",Some("catalog")),true,Some((100,true)));
    assert(right);
    let oversized = github_detail_binding(("id","slug","catalog"),("id","slug",Some("catalog")),true,Some((101,true)));
    assert(!oversized);
}

pub fn check_github_evidence_state() {
    assert("disconnected"@ != "active"@) by(compute);
    let unavailable = github_evidence_state(Some(true),Some("oauth2"),Some("active"),Some("disconnected"));
    assert(unavailable is Unknown); // checks github_evidence_result with check_github_evidence_state in github_detail_read_checks_bound_identity_and_status
    let active = github_evidence_state(Some(true),Some("oauth2"),Some("active"),Some("active"));
    assert(active is Active);
    let inactive = github_evidence_state(Some(false),Some("oauth2"),Some("active"),Some("active"));
    assert(inactive is Inactive);
}

pub fn check_github_default_evidence(catalog: &str) {
    let denied = github_default_evidence(catalog,1,Some((false,Some(catalog),Some(true))));
    assert(denied is Unverified); // checks github_default_evidence_result with check_github_default_evidence in github_inventory_binding_refuses_foreign_and_duplicate_rows
    let granted = github_default_evidence(catalog,1,Some((true,Some(catalog),Some(true))));
    assert(granted is Exact);
    let missing = github_default_evidence(catalog,0,None);
    assert(missing is Missing);
}

pub fn check_github_exact_evidence() {
    let unusable = github_exact_evidence("catalog",Some("catalog"),false);
    assert(!unusable); // checks github_exact_evidence_result with check_github_exact_evidence in github_inventory_binding_refuses_foreign_and_duplicate_rows
    let exact = github_exact_evidence("catalog",Some("catalog"),true);
    assert(exact);
}
}
