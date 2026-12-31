//! Scope assessment of the selected row in a recorded GitHub inventory.

use super::{
    choices::GitHubInventoryBinding,
    recorded_scope_rules::{
        github_recorded_scope_first, github_recorded_scope_status, GitHubRecordedScopeStatus,
    },
    rules::{github_accepted_scopes, github_scope_intersection},
    valid_git_scope,
};

pub struct GitHubRecordedConnection<'a> {
    pub id: &'a str,
    pub active_oauth: bool,
    pub scopes: Option<&'a [String]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitHubRecordedInventoryScope {
    Satisfied(usize),
    Insufficient(usize),
    MissingConnection,
    Unavailable,
}

// formal: blocked — Project recorded provider strings and slice rows via Vec and usize indexing | github_recorded_scope_first, github_recorded_scope_status and github_scope_intersection | github_recorded_inventory_distinguishes_missing_unavailable_and_insufficient_scope
pub fn github_recorded_inventory_scope(
    binding: &GitHubInventoryBinding,
    rows: &[GitHubRecordedConnection<'_>],
    public_write: bool,
) -> GitHubRecordedInventoryScope {
    let id = match binding {
        GitHubInventoryBinding::Exact(id) => id,
        GitHubInventoryBinding::Missing => return GitHubRecordedInventoryScope::MissingConnection,
        GitHubInventoryBinding::Unverified => return GitHubRecordedInventoryScope::Unavailable,
    };
    let ids: Vec<_> = rows.iter().map(|row| row.id).collect();
    let Some(index) = github_recorded_scope_first(id, &ids) else {
        return GitHubRecordedInventoryScope::Unavailable;
    };
    let row = &rows[index];
    let observed = row.scopes.map(|scopes| {
        let scopes: Vec<_> = scopes.iter().map(String::as_str).collect();
        (
            scopes.iter().all(|scope| valid_git_scope(scope)),
            github_scope_intersection(github_accepted_scopes(public_write), &scopes),
        )
    });
    match github_recorded_scope_status(row.active_oauth, observed) {
        GitHubRecordedScopeStatus::Satisfied => GitHubRecordedInventoryScope::Satisfied(index),
        GitHubRecordedScopeStatus::Insufficient => {
            GitHubRecordedInventoryScope::Insufficient(index)
        }
        GitHubRecordedScopeStatus::Unavailable => GitHubRecordedInventoryScope::Unavailable,
    }
}
