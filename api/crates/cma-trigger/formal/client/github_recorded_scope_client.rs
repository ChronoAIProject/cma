use cma_trigger::nyxid::github::recorded_scope_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_github_recorded_scope_first(id: &str, ids: &[&str]) {
    let choices = ["selected", "selected"];
    assert(choices@[0]@ == "selected"@);
    let first = github_recorded_scope_first("selected",&choices);
    assert(first == Some(0)); // checks github_recorded_scope_first_result with check_github_recorded_scope_first in github_recorded_inventory_distinguishes_missing_unavailable_and_insufficient_scope
    let missing = github_recorded_scope_first("selected",&[]);
    assert(missing is None);
    let picked = github_recorded_scope_first(id,ids);
    assert(picked is Some ==> (picked->0 as int) < ids@.len() && ids@[picked->0 as int]@ == id@);
}

pub fn check_github_recorded_scope_status(active: bool) {
    let inactive = github_recorded_scope_status(false,Some((true,true)));
    assert(inactive is Unavailable); // checks github_recorded_scope_status_result with check_github_recorded_scope_status in github_recorded_inventory_distinguishes_missing_unavailable_and_insufficient_scope
    let sufficient = github_recorded_scope_status(true,Some((true,true)));
    assert(sufficient is Satisfied);
    let weak = github_recorded_scope_status(true,Some((true,false)));
    assert(weak is Insufficient);
    let no_scopes = github_recorded_scope_status(active,None);
    assert(no_scopes is Unavailable);
}

pub fn check_github_recorded_scope_assessment(requested: &str) {
    assert("other"@ != "selected"@) by(compute);
    let foreign = github_recorded_scope_assessment("selected",true,GitHubRecordedScopeEvidence::Satisfied("other"));
    assert(foreign == Some(GitHubRecordedScopeStatus::Unavailable)); // checks github_recorded_scope_assessment_result with check_github_recorded_scope_assessment in github_recorded_assessment_accepts_only_evidence_for_the_requested_id
    let matching = github_recorded_scope_assessment(requested,true,GitHubRecordedScopeEvidence::Insufficient(requested));
    assert(matching == Some(GitHubRecordedScopeStatus::Insufficient));
    let invalid = github_recorded_scope_assessment("bad/id",false,GitHubRecordedScopeEvidence::Satisfied("bad/id"));
    assert(invalid is None);
}
}
