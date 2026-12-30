use vstd::string::StringSliceAdditionalSpecFns;

verus! {

use super::rules::github_token_byte;

pub open spec fn github_recorded_scope_first_result(id: &str,ids: &[&str],result: Option<usize>) -> bool {
    &&& result is None ==> (forall|i:int| 0 <= i < ids@.len() ==> (#[trigger] ids@[i])@ != id@)
    &&& result is Some ==> {
        let index = result->0 as int;
        &&& 0 <= index < ids@.len()
        &&& ids@[index]@ == id@
        &&& forall|i:int| 0 <= i < index ==> (#[trigger] ids@[i])@ != id@
    }
}

pub open spec fn github_recorded_scope_status_result(active: bool,observed: Option<(bool,bool)>,
    result: GitHubRecordedScopeStatus) -> bool {
    &&& (result is Satisfied) == (active && observed == Some((true,true)))
    &&& (result is Insufficient) == (active && observed == Some((true,false)))
    &&& (result is Unavailable) == (!(active && (observed == Some((true,true)) || observed == Some((true,false)))))
}

pub open spec fn github_recorded_scope_assessment_result(requested: &str,
    evidence: GitHubRecordedScopeEvidence,result: Option<GitHubRecordedScopeStatus>) -> bool {
    let id_valid = 0 < requested.spec_bytes().len() <= 128
        && forall|i:int| 0 <= i < requested.spec_bytes().len()
            ==> github_token_byte(#[trigger] requested.spec_bytes()[i], GitHubTokenKind::BrowserId);
    let satisfied = match evidence { GitHubRecordedScopeEvidence::Satisfied(id) => id@ == requested@, _ => false };
    let insufficient = match evidence { GitHubRecordedScopeEvidence::Insufficient(id) => id@ == requested@, _ => false };
    &&& (result is None) == !id_valid
    &&& (result == Some(GitHubRecordedScopeStatus::Satisfied)) == (id_valid && satisfied)
    &&& (result == Some(GitHubRecordedScopeStatus::Insufficient)) == (id_valid && insufficient)
    &&& (result == Some(GitHubRecordedScopeStatus::Unavailable)) == (id_valid && !satisfied && !insufficient)
}
}
