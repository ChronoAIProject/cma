verus! {

use super::rules::github_token_grammar;

pub open spec fn github_verification_connection_result(retained: Option<&str>,requested: Option<&str>,
    result: Option<&str>) -> bool {
    &&& (result is Some) == (retained is Some || requested is Some)
    &&& retained is Some ==> result->0@ == retained->0@
    &&& retained is None && requested is Some ==> result->0@ == requested->0@
}

pub open spec fn github_verification_scope_result(public_write: Option<bool>, catalog_id: &[u8],
    active: bool, scopes: &[&str], result: GitHubVerificationScope) -> bool {
    let repo = exists|i:int| 0 <= i < scopes@.len() && (#[trigger] scopes@[i])@ == "repo"@;
    let compat_authority = active && github_token_grammar(catalog_id, GitHubTokenKind::BrowserId) && repo;
    &&& (result is PublicWrite) == (public_write == Some(true))
    &&& (result is Read) == (public_write == Some(false) || public_write is None && compat_authority)
    &&& (result is Refused) == (public_write is None && !compat_authority)
}
}
