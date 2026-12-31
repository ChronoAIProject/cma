//! Exact provider scope, identity and repository-component decisions.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitHubTokenKind {
    BrowserId,
    AccountLogin,
    Scope,
    RepositoryComponent,
}

// Rule — Accept only the grammar and byte bound of the observed provider token.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures github_token_result(value, kind, result)))]
pub fn github_token_valid(value: &[u8], kind: GitHubTokenKind) -> bool {
    let (maximum, colon, dot) = match kind {
        GitHubTokenKind::BrowserId => (128, false, false),
        GitHubTokenKind::AccountLogin => (100, false, false),
        GitHubTokenKind::Scope => (usize::MAX, true, false),
        GitHubTokenKind::RepositoryComponent => (100, false, true),
    };
    if value.is_empty() || value.len() > maximum || dot && (value == b"." || value == b"..") {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= value.len(), github_token_shape(value,kind),
            forall|j:int| 0 <= j < i ==> github_token_byte(#[trigger] value@[j],kind),
            colon == (kind is Scope), dot == (kind is RepositoryComponent),
        decreases value.len()-i,
    ))]
    while i < value.len() {
        let byte = value[i];
        if !(matches!(byte, b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' | b'-' | b'_')
            || colon && byte == b':'
            || dot && byte == b'.')
        {
            return false;
        }
        i += 1;
    }
    true
}

// Rule — A live account observation identifies a nonzero numeric account and a bounded login.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures github_account_result(id,login,result)))]
pub fn github_account_valid(id: u64, login: &[u8]) -> bool {
    id != 0 && github_token_valid(login, GitHubTokenKind::AccountLogin)
}

// Rule — Read exactly one textual scope header; preserve its borrowed value.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures github_header_result(values,result)))]
pub fn github_header_text<'a>(values: &[Option<&'a str>]) -> Option<&'a str> {
    if values.len() == 1 {
        values[0]
    } else {
        None
    }
}

// Rule — A scope observation contains at most 100 well-formed scope spellings.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures github_scope_set_result(scopes,result)))]
pub fn github_scope_set_valid(scopes: &[&[u8]]) -> bool {
    if scopes.len() > 100 {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= scopes.len(), scopes.len() <= 100,
            forall|j:int| 0 <= j < i ==> github_token_grammar(#[trigger] scopes@[j],GitHubTokenKind::Scope),
        decreases scopes.len()-i,
    ))]
    while i < scopes.len() {
        if !github_token_valid(scopes[i], GitHubTokenKind::Scope) {
            return false;
        }
        i += 1;
    }
    true
}

// Rule — Public repository writes accept either scope; private reads require repo.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures github_accepted_scopes_result(public_write,result)))]
pub fn github_accepted_scopes(public_write: bool) -> &'static [&'static str] {
    if public_write {
        &["public_repo", "repo"]
    } else {
        &["repo"]
    }
}

// Rule — A recorded scope satisfies the requirement exactly when the accepted
// and observed sets intersect. Observations are never broadened by prefixes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures github_scope_intersection_result(accepted,observed,result)))]
pub fn github_scope_intersection(accepted: &[&str], observed: &[&str]) -> bool {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        i <= observed.len(),
        forall|j:int,k:int| 0 <= j < i && 0 <= k < accepted@.len()
            ==> (#[trigger] observed@[j])@ != (#[trigger] accepted@[k])@,
        decreases observed.len()-i,
    ))]
    while i < observed.len() {
        let mut j = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(invariant
            i < observed.len(), j <= accepted.len(),
            forall|k:int| 0 <= k < j
                ==> observed@[i as int]@ != (#[trigger] accepted@[k])@,
            decreases accepted.len()-j,
        ))]
        while j < accepted.len() {
            if observed[i] == accepted[j] {
                return true;
            }
            j += 1;
        }
        i += 1;
    }
    false
}
