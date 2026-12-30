use layer1_public::rest::repository_connection_facts::{
    GitHubConnectionActions, GitHubConnectionFacts, GitHubInventoryFacts, GitHubInventoryStatus,
    RepositoryAccessProjection,
};
use layer2_core::now_rfc3339;

use super::*;
use crate::github::{GitHubRepositoryNeed, GITHUB_SERVICE};
use serde_json::value::RawValue;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RepositoryAccessRequest {
    target: ConnectionTarget,
    #[serde(default, rename = "active")]
    _active: Option<ActiveConnection>,
    #[serde(default)]
    github_operation: Option<GitHubRepositoryNeed>,
    #[serde(default)]
    github_connection_id: Option<String>,
}

#[derive(Serialize)]
struct RepositoryAccessReport {
    owner: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    github: Option<Box<RawValue>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    github_scope_check: Option<Box<RawValue>>,
    #[serde(flatten)]
    projection: RepositoryAccessProjection,
}

pub async fn report<C>(
    State(state): State<Arc<BrowserConnections>>,
    caller: C,
    Json(request): Json<RepositoryAccessRequest>,
) -> Result<Response, ConnectionError>
where
    C: Into<Caller>,
{
    let caller = caller.into();
    let broker = state
        .repository_access
        .as_ref()
        .ok_or(ConnectionError::NotFound)?;
    if request.github_operation.is_some() && !state.repository_scope_check {
        return Err(ConnectionError::NotFound);
    }
    let resolved = state
        .targets
        .repository_target(&caller, &request.target)
        .await?;
    if !resolved
        .services
        .iter()
        .any(|service| service.as_str() == GITHUB_SERVICE)
    {
        return Err(ConnectionError::Invalid);
    }
    if request.github_connection_id.is_some() && request.github_operation.is_none() {
        return Err(ConnectionError::Invalid);
    }
    let observe_accounts = crate::rules::observe_repository_accounts(
        state.github_connection_approval,
        matches!(&request.target, ConnectionTarget::AgentServiceAccess { .. }),
    );
    let github = broker
        .github_connections(&caller.subject, observe_accounts)
        .await;
    let inventory_checked_at = now_rfc3339();
    let scope_evidence = if let Some(operation) = request.github_operation {
        match request.github_connection_id.as_deref() {
            Some(id) => Some(
                broker
                    .exact_github_scope_check(&caller.subject, id, operation)
                    .await,
            ),
            None => github.as_ref().map(|github| github.scope_check(operation)),
        }
    } else {
        None
    };
    let checked_at = now_rfc3339();
    let assessment = request.github_connection_id.as_deref().and_then(|id| {
        let operation = request.github_operation?;
        scope_evidence
            .as_ref()?
            .assessment(id, operation, checked_at.clone())
    });
    let github_scope_check = request.github_operation.map(|operation| {
        scope_evidence.as_ref().map_or_else(
            || {
                #[derive(Serialize)]
                struct CheckUnavailable {
                    operation: GitHubRepositoryNeed,
                    status: &'static str,
                }

                serde_json::value::to_raw_value(&CheckUnavailable {
                    operation,
                    status: "verification_unavailable",
                })
                .expect("repository scope status is JSON data")
            },
            |evidence| evidence.report(operation),
        )
    });
    let inventory = github.as_ref().map_or_else(
        || GitHubInventoryFacts {
            status: GitHubInventoryStatus::Unavailable,
            connections: Vec::new(),
        },
        |github| github.facts(&caller.subject, &inventory_checked_at),
    );
    let actions = GitHubConnectionActions {
        can_preview: state.repository_scope_check && github.is_some(),
        can_approve_exact_connection: observe_accounts && github.is_some(),
        can_replace_retained_task_connection: false,
        manage_url: github.as_ref().map(|github| github.manage_url().to_owned()),
        new_connection: None,
    };
    Ok(no_store(RepositoryAccessReport {
        owner: caller.subject.to_string(),
        github: github.map(|inventory| inventory.report()),
        github_scope_check,
        projection: RepositoryAccessProjection {
            ux_v1: Some(GitHubConnectionFacts {
                target: request.target,
                checked_at,
                inventory,
                binding: resolved.binding,
                assessment,
                actions,
            }),
        },
    }))
}
