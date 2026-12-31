use super::*;
use crate::github::{
    GitHubAssessment, GitHubBindingFacts, GitHubInventoryFacts, GitHubInventoryStatus,
    GitHubRepositoryNeed, GITHUB_SERVICE,
};
use crate::rules::{repository_port, repository_scope, RepositoryScope};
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
    ux_v1: GitHubConnectionFacts,
}

#[derive(Serialize)]
struct GitHubConnectionFacts {
    target: ConnectionTarget,
    checked_at: String,
    inventory: GitHubInventoryFacts,
    binding: GitHubBindingFacts,
    #[serde(skip_serializing_if = "Option::is_none")]
    assessment: Option<GitHubAssessment>,
    actions: GitHubConnectionActions,
}

#[derive(Serialize)]
struct GitHubConnectionActions {
    can_preview: bool,
    can_approve_exact_connection: bool,
    can_replace_retained_task_connection: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    manage_url: Option<String>,
}

// formal: blocked — ConnectionTargets and the repository broker supply target, inventory and exact-connection evidence to the checked scope and approval decisions. Serde emits the resulting facts. | repository_projection_authorizes_before_provider_reads_and_checks_only_the_selection
pub async fn report<C>(
    State(state): State<Arc<BrowserConnections>>,
    caller: C,
    Json(request): Json<RepositoryAccessRequest>,
) -> Result<Response, ConnectionError>
where
    C: Into<Caller>,
{
    let caller = caller.into();
    let broker = repository_port(
        state.repository_access.as_ref(),
        state.repository_scope_check,
        request.github_operation.is_some(),
    )?;
    let resolved = state
        .targets
        .repository_target(&caller, &request.target)
        .await?;
    let services = resolved
        .services
        .iter()
        .map(|service| service.as_str())
        .collect::<Vec<_>>();
    if !crate::rules::contains_service(GITHUB_SERVICE, &services) {
        return Err(ConnectionError::Invalid);
    }
    let scope = repository_scope(
        request.github_operation,
        request.github_connection_id.as_deref(),
    )?;
    let observe_accounts = crate::rules::observe_repository_accounts(
        state.github_connection_approval,
        matches!(&request.target, ConnectionTarget::AgentServiceAccess { .. }),
    );
    let github = broker
        .github_connections(&caller.subject, observe_accounts)
        .await;
    let inventory_checked_at = rfc3339_at(SystemTime::now());
    let scope_evidence = match &scope {
        Some(RepositoryScope::Exact { id, operation }) => Some(
            broker
                .exact_github_scope_check(&caller.subject, id, *operation)
                .await,
        ),
        Some(RepositoryScope::Inventory(operation)) => {
            github.as_ref().map(|github| github.scope_check(*operation))
        }
        None => None,
    };
    let checked_at = rfc3339_at(SystemTime::now());
    let assessment = match scope {
        Some(RepositoryScope::Exact { id, operation }) => scope_evidence
            .as_ref()
            .and_then(|evidence| evidence.assessment(id, operation, checked_at.clone())),
        _ => None,
    };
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
    let (can_preview, can_approve_exact_connection) = crate::rules::repository_actions(
        github.is_some(),
        state.repository_scope_check,
        observe_accounts,
    );
    let actions = GitHubConnectionActions {
        can_preview,
        can_approve_exact_connection,
        can_replace_retained_task_connection: false,
        manage_url: github.as_ref().map(|github| github.manage_url().to_owned()),
    };
    Ok(no_store(RepositoryAccessReport {
        owner: caller.subject.to_string(),
        github: github.map(|inventory| inventory.report()),
        github_scope_check,
        ux_v1: GitHubConnectionFacts {
            target: request.target,
            checked_at,
            inventory,
            binding: resolved.binding,
            assessment,
            actions,
        },
    }))
}
