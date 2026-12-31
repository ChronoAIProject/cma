verus! {

pub open spec fn github_token_byte(byte: u8, kind: GitHubTokenKind) -> bool {
    ||| b'0' <= byte <= b'9'
    ||| b'a' <= byte <= b'z'
    ||| b'A' <= byte <= b'Z'
    ||| byte == b'-' || byte == b'_'
    ||| kind is Scope && byte == b':'
    ||| kind is RepositoryComponent && byte == b'.'
}

pub open spec fn github_token_shape(value: &[u8], kind: GitHubTokenKind) -> bool {
    &&& value@.len() > 0
    &&& kind is BrowserId ==> value@.len() <= 128
    &&& (kind is AccountLogin || kind is RepositoryComponent) ==> value@.len() <= 100
    &&& kind is RepositoryComponent ==> !(value@ =~= b"."@) && !(value@ =~= b".."@)
}

pub open spec fn github_token_grammar(value: &[u8], kind: GitHubTokenKind) -> bool {
    github_token_shape(value,kind)
        && forall|i:int| 0 <= i < value@.len() ==> github_token_byte(#[trigger] value@[i],kind)
}

pub open spec fn github_account_result(id: u64, login: &[u8], result: bool) -> bool {
    &&& id == 0 ==> !result
    &&& id != 0 ==> github_token_result(login,GitHubTokenKind::AccountLogin,result)
}

pub open spec fn github_token_result(value: &[u8], kind: GitHubTokenKind, result: bool) -> bool {
    result == github_token_grammar(value,kind)
}

pub open spec fn github_header_result(values: &[Option<&str>], result: Option<&str>) -> bool {
    &&& values@.len() != 1 ==> result is None
    &&& values@.len() == 1 ==> result == values@[0]
}

pub open spec fn github_scope_set_result(scopes: &[&[u8]], result: bool) -> bool {
    result == (scopes@.len() <= 100
        && forall|i:int| 0 <= i < scopes@.len() ==> github_token_grammar(#[trigger] scopes@[i],GitHubTokenKind::Scope))
}

pub open spec fn github_accepted_scopes_result(public_write: bool, result: &[&str]) -> bool {
    &&& public_write ==> result@.len() == 2 && result@[0]@ == "public_repo"@ && result@[1]@ == "repo"@
    &&& !public_write ==> result@.len() == 1 && result@[0]@ == "repo"@
}

pub open spec fn github_scope_intersection_result(accepted: &[&str], observed: &[&str], result: bool) -> bool {
    result == (exists|j:int,k:int| 0 <= j < observed@.len() && 0 <= k < accepted@.len()
        && (#[trigger] observed@[j])@ == (#[trigger] accepted@[k])@)
}

}
