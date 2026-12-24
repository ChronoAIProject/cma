//! Definitions that move to `cma-sandbox-ops`.

use super::*;

impl GitHubScopeCheck {
    pub(crate) fn assessment(
        &self,
        connection_id: &str,
        operation: GitHubRepositoryNeed,
        checked_at: String,
    ) -> Option<GitHubAssessment> {
        if !valid_browser_id(connection_id) {
            return None;
        }
        let (scope_status, missing_capabilities) = match self {
            Self::ScopeSatisfied { connection_id: id } if id == connection_id => {
                (GitHubScopeStatus::Satisfied, Vec::new())
            }
            Self::InsufficientScope {
                connection_id: id, ..
            } if id == connection_id => (GitHubScopeStatus::Insufficient, vec![operation]),
            _ => (GitHubScopeStatus::Unknown, Vec::new()),
        };
        let accepted_scope_sets = accepted_scopes(operation)
            .iter()
            .map(|scope| vec![(*scope).to_owned()])
            .collect();
        Some(GitHubAssessment {
            connection_id: connection_id.to_owned(),
            operation,
            scope_status,
            missing_capabilities,
            accepted_scope_sets,
            repository_status: GitHubResourceCheckStatus::NotChecked,
            reference_status: GitHubResourceCheckStatus::NotChecked,
            checked_at,
        })
    }
}
