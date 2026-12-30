use cma_trigger::nyxid::github::{recorded_scope_rules::*, rules::*};
use vstd::string::{is_ascii_spec_bytes, StringSliceAdditionalSpecFns};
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
    proof {
        reveal_strlit("y");
        is_ascii_spec_bytes("y");
    }
    assert("y"@ =~= seq!['y']);
    assert("y".spec_bytes() =~= seq![b'y']);
    let id = "x".as_bytes();
    proof {
        reveal_strlit("x");
        is_ascii_spec_bytes("x");
    }
    assert("x"@ =~= seq!['x']);
    assert("x".spec_bytes() =~= seq![b'x']);
    assert(id@[0] == b'x' && id@.len() == 1);
    assert(id@ != "y".spec_bytes());
    assert(github_token_shape(id,GitHubTokenKind::BrowserId));
    assert forall|i:int| 0 <= i < id@.len() implies
        github_token_byte(#[trigger] id@[i],GitHubTokenKind::BrowserId) by {
            assert(i == 0);
        }
    let foreign = github_recorded_scope_assessment("x",GitHubRecordedScopeEvidence::Satisfied("y"));
    assert(foreign == Some(GitHubRecordedScopeStatus::Unavailable)); // checks github_recorded_scope_assessment_result with check_github_recorded_scope_assessment in github_recorded_assessment_accepts_only_evidence_for_the_requested_id
    let matching = github_recorded_scope_assessment("x",GitHubRecordedScopeEvidence::Insufficient("x"));
    assert(matching == Some(GitHubRecordedScopeStatus::Insufficient));
    proof {
        reveal_strlit("/");
        is_ascii_spec_bytes("/");
    }
    assert("/"@ =~= seq!['/']);
    assert("/".spec_bytes() =~= seq![b'/']);
    let bad = "/".as_bytes();
    assert(!github_token_byte(bad@[0],GitHubTokenKind::BrowserId));
    let invalid = github_recorded_scope_assessment("/",GitHubRecordedScopeEvidence::Satisfied(requested));
    assert(invalid is None);
}
}
