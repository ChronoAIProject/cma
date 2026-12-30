//! Launch reuse discovery over the bounded Sandbox model query ports.

use crate::rules::{
    discovery_page_ids, replace_discovery_candidate, reusable_agent_lifecycle,
    reusable_workspace_lifecycle, trigger_origin_match, valid_origin_id_observation, DiscoveryPage,
    ReusableAgentState, ReusableWorkspaceState,
};
use layer2_core::ids::{SandboxProfileId, WorkspaceProfileId};
use layer2_core::profiles::content_digest;
use layer2_core::sandbox::store::{
    AgentStore, Page, PageRequest, SandboxStore, SandboxStoreError, WorkspaceStore, MAX_PAGE_SIZE,
};
use layer2_core::sandbox::{
    Agent, AgentOrigin, AgentStatus, Sandbox, SandboxStatus, Workspace, WorkspaceStatus,
};
use layer2_core::trigger_domain::{Launch, LaunchContextReader, LaunchResolutionError, TriggerId};
use layer2_core::{seconds_from_rfc3339, SandboxId, SubjectId};

/// The storage adapter resolves one committed admission key from durable evidence.
#[async_trait::async_trait]
pub trait AdmissionKeyReader: Send + Sync {
    async fn read_admission_key(
        &self,
        launch: &Launch,
        origin: &AgentOrigin,
        key: &str,
    ) -> Result<Option<Agent>, LaunchResolutionError>;
}

/// Discover eligible resources through existing owner-scoped inventory and admission ports.
pub struct LaunchContextDiscovery<'a, S: ?Sized, A: ?Sized> {
    store: &'a S,
    admissions: &'a A,
}

impl<'a, S: ?Sized, A: ?Sized> LaunchContextDiscovery<'a, S, A> {
    // formal: no decision — Carry the supplied inventory and admission references for Launch discovery.
    pub fn new(store: &'a S, admissions: &'a A) -> Self {
        Self { store, admissions }
    }
}

struct Ranked<T> {
    created_at: u64,
    id: String,
    value: T,
}

#[async_trait::async_trait]
impl<S, A> LaunchContextReader for LaunchContextDiscovery<'_, S, A>
where
    S: SandboxStore + WorkspaceStore + AgentStore + ?Sized,
    A: AdmissionKeyReader + ?Sized,
{
    // Open proof obligation — Read both canonical keys in order and reconcile at most one Agent. The verified admission_candidate_choice covers candidate identity. content_digest uses Serde and SHA-256; the two async AdmissionKeyReader calls still need an ordered read plan and exact key construction. Boundary: launch_service_cases::committed_agent_discovery_preserves_admission_key_order_and_exact_candidate.
    async fn admitted_trigger_agent(
        &self,
        launch: &layer2_core::trigger_domain::Launch,
    ) -> Result<Option<Agent>, LaunchResolutionError> {
        let origin = AgentOrigin::Trigger {
            trigger_id: launch.trigger_id.to_string(),
            launch_id: launch.id.to_string(),
        };
        let digest = content_digest(&origin).map_err(|error| corrupt(&error.to_string()))?;
        // Both are canonical AgentService keys. ResumeExisting may create a new
        // Agent with the profile key instead of adopting a prior Agent.
        let first = self
            .admissions
            .read_admission_key(launch, &origin, &format!("trigger:{digest}"))
            .await?;
        let second = self
            .admissions
            .read_admission_key(launch, &origin, &format!("trigger-profile:{digest}"))
            .await?;
        match crate::rules::admission_candidate_choice(
            first.as_ref().map(|agent| agent.id.as_str()),
            second.as_ref().map(|agent| agent.id.as_str()),
        ) {
            crate::rules::AdmissionChoice::First => Ok(first),
            crate::rules::AdmissionChoice::Second => Ok(second),
            crate::rules::AdmissionChoice::Missing => Ok(None),
            crate::rules::AdmissionChoice::RefuseDifferent => {
                Err(corrupt("Launch admission keys identify different Agents"))
            }
        }
    }

    async fn owned_sandbox(
        &self,
        owner: &SubjectId,
        id: &SandboxId,
    ) -> Result<Option<Sandbox>, LaunchResolutionError> {
        let sandbox = SandboxStore::get_sandbox(self.store, id)
            .await
            .map_err(|error| query_error("read owned Launch Sandbox", error))?;
        Ok(sandbox
            .filter(|sandbox| sandbox.owner == *owner && sandbox.status != SandboxStatus::Retired))
    }

    async fn owned_agent(
        &self,
        owner: &SubjectId,
        agent_id: &layer2_core::AgentId,
    ) -> Result<Option<Agent>, LaunchResolutionError> {
        let agent = AgentStore::get_agent(self.store, agent_id)
            .await
            .map_err(|error| query_error("read owned Launch Agent", error))?;
        Ok(agent.filter(|agent| agent.owner == *owner))
    }

    async fn newest_matching_sandbox(
        &self,
        owner: &SubjectId,
        profile_id: &SandboxProfileId,
    ) -> Result<Option<Sandbox>, LaunchResolutionError> {
        let mut after = None;
        let mut newest = None;
        loop {
            let page =
                SandboxStore::list_sandboxes(self.store, owner, &page_request(after.clone()))
                    .await
                    .map_err(|error| query_error("list owner Sandboxes", error))?;
            validate_sandbox_page(&page, after.as_deref())?;
            for sandbox in page.items {
                if sandbox.owner != *owner {
                    return Err(corrupt("Sandbox query escaped its owner scope"));
                }
                if sandbox.profile.id == *profile_id && sandbox.status != SandboxStatus::Retired {
                    validate_resource_id(sandbox.id.as_str(), "sbx_", "Sandbox")?;
                    rank_newest(
                        &mut newest,
                        sandbox.created_at.clone(),
                        sandbox.id.as_str().to_owned(),
                        sandbox,
                        "Sandbox",
                    )?;
                }
            }
            let Some(next) = page.next else {
                break;
            };
            after = Some(next);
        }
        Ok(newest.map(|ranked| ranked.value))
    }

    async fn matching_workspace(
        &self,
        owner: &SubjectId,
        sandbox_id: &SandboxId,
        profile_id: &WorkspaceProfileId,
    ) -> Result<Option<Workspace>, LaunchResolutionError> {
        let mut after = None;
        let mut newest = None;
        loop {
            let page = WorkspaceStore::list_workspaces(
                self.store,
                sandbox_id,
                &page_request(after.clone()),
            )
            .await
            .map_err(|error| query_error("list Sandbox Workspaces", error))?;
            validate_workspace_page(&page, after.as_deref())?;
            for workspace in page.items {
                if workspace.sandbox_id != *sandbox_id {
                    return Err(corrupt("Workspace query escaped its Sandbox scope"));
                }
                if workspace.owner != *owner {
                    return Err(corrupt("Workspace owner disagrees with its Sandbox owner"));
                }
                if workspace.profile.id == *profile_id
                    && workspace.status != WorkspaceStatus::Removed
                {
                    validate_reusable_workspace(&workspace)?;
                    rank_newest(
                        &mut newest,
                        workspace.created_at.clone(),
                        workspace.id.as_str().to_owned(),
                        workspace,
                        "Workspace",
                    )?;
                }
            }
            let Some(next) = page.next else {
                break;
            };
            after = Some(next);
        }
        Ok(newest.map(|ranked| ranked.value))
    }

    async fn newest_live_trigger_agent(
        &self,
        owner: &SubjectId,
        trigger_id: &TriggerId,
    ) -> Result<Option<Agent>, LaunchResolutionError> {
        let mut after = None;
        let mut newest = None;
        loop {
            let page = AgentStore::list_agents(self.store, owner, &page_request(after.clone()))
                .await
                .map_err(|error| query_error("list owner Agents", error))?;
            validate_agent_page(&page, after.as_deref())?;
            for agent in page.items {
                if agent.owner != *owner {
                    return Err(corrupt("Agent query escaped its owner scope"));
                }
                if agent.status.is_live() && trigger_origin_matches(&agent.origin, trigger_id)? {
                    validate_live_agent(&agent)?;
                    agent.validate_conversation().map_err(|error| {
                        corrupt(&format!("matching Agent conversation is invalid: {error}"))
                    })?;
                    rank_newest(
                        &mut newest,
                        agent.created_at.clone(),
                        agent.id.as_str().to_owned(),
                        agent,
                        "Agent",
                    )?;
                }
            }
            let Some(next) = page.next else {
                break;
            };
            after = Some(next);
        }
        Ok(newest.map(|ranked| ranked.value))
    }
}

fn page_request(cursor: Option<String>) -> PageRequest {
    PageRequest {
        limit: MAX_PAGE_SIZE,
        cursor,
    }
}

fn validate_sandbox_page(
    page: &Page<Sandbox>,
    after: Option<&str>,
) -> Result<(), LaunchResolutionError> {
    let ids = page
        .items
        .iter()
        .map(|sandbox| sandbox.id.as_str())
        .collect::<Vec<_>>();
    validate_page_order(&ids, page.next.as_deref(), after, "Sandbox")
}

fn validate_workspace_page(
    page: &Page<Workspace>,
    after: Option<&str>,
) -> Result<(), LaunchResolutionError> {
    let ids = page
        .items
        .iter()
        .map(|workspace| workspace.id.as_str())
        .collect::<Vec<_>>();
    validate_page_order(&ids, page.next.as_deref(), after, "Workspace")
}

fn validate_agent_page(
    page: &Page<Agent>,
    after: Option<&str>,
) -> Result<(), LaunchResolutionError> {
    let ids = page
        .items
        .iter()
        .map(|agent| agent.id.as_str())
        .collect::<Vec<_>>();
    validate_page_order(&ids, page.next.as_deref(), after, "Agent")
}

// The retained ID strings are borrowed as raw UTF-8 bytes, which preserves Rust's string ordering.
fn validate_page_order(
    ids: &[&str],
    next: Option<&str>,
    after: Option<&str>,
    resource: &str,
) -> Result<(), LaunchResolutionError> {
    let ids: Vec<_> = ids.iter().map(|id| id.as_bytes()).collect();
    match discovery_page_ids(
        &ids,
        next.map(str::as_bytes),
        after.map(str::as_bytes),
        usize::from(MAX_PAGE_SIZE),
    ) {
        DiscoveryPage::Accept => Ok(()),
        DiscoveryPage::RefuseBound => Err(corrupt(&format!(
            "{resource} query exceeded its page bound"
        ))),
        DiscoveryPage::RefuseOrder => Err(corrupt(&format!(
            "{resource} query returned non-deterministic ordering"
        ))),
        DiscoveryPage::RefuseCursor => Err(corrupt(&format!(
            "{resource} query returned an invalid continuation cursor"
        ))),
    }
}

fn rank_newest<T>(
    newest: &mut Option<Ranked<T>>,
    created_at: String,
    id: String,
    value: T,
    resource: &str,
) -> Result<(), LaunchResolutionError> {
    let created_at = seconds_from_rfc3339(&created_at)
        .ok_or_else(|| corrupt(&format!("matching {resource} has an invalid creation time")))?;
    let replace = replace_discovery_candidate(
        newest.as_ref().map(|current| current.created_at),
        created_at,
        newest
            .as_ref()
            .is_some_and(|current| id.as_str() > current.id.as_str()),
    );
    if replace {
        *newest = Some(Ranked {
            created_at,
            id,
            value,
        });
    }
    Ok(())
}

fn validate_resource_id(
    value: &str,
    prefix: &str,
    resource: &str,
) -> Result<(), LaunchResolutionError> {
    if !value.starts_with(prefix) || value.len() == prefix.len() {
        return Err(corrupt(&format!(
            "matching {resource} has an invalid resource ID"
        )));
    }
    Ok(())
}

fn validate_reusable_workspace(workspace: &Workspace) -> Result<(), LaunchResolutionError> {
    validate_resource_id(workspace.id.as_str(), "wks_", "Workspace")?;
    workspace
        .validate_origin()
        .map_err(|error| corrupt(&format!("matching Workspace is invalid: {error}")))?;

    let state = match workspace.status {
        WorkspaceStatus::Preparing => ReusableWorkspaceState::Preparing,
        WorkspaceStatus::Ready => ReusableWorkspaceState::Ready,
        WorkspaceStatus::Failed => ReusableWorkspaceState::Failed,
        WorkspaceStatus::Removing => ReusableWorkspaceState::Removing,
        WorkspaceStatus::Removed => ReusableWorkspaceState::Removed,
    };
    if !reusable_workspace_lifecycle(
        state,
        workspace.failed.is_some(),
        workspace
            .ready_at
            .as_deref()
            .map(|value| seconds_from_rfc3339(value).is_some()),
        workspace.resolved_commit.is_some(),
        workspace.removed_at.is_some(),
    ) {
        return Err(corrupt("matching Workspace has an invalid lifecycle"));
    }
    Ok(())
}

fn validate_live_agent(agent: &Agent) -> Result<(), LaunchResolutionError> {
    let state = match agent.status {
        AgentStatus::Starting => ReusableAgentState::Starting,
        AgentStatus::Ready => ReusableAgentState::Ready,
        AgentStatus::Working => ReusableAgentState::Working,
        AgentStatus::WaitingApproval => ReusableAgentState::WaitingApproval,
        AgentStatus::Paused => ReusableAgentState::Paused,
        AgentStatus::Stopping => ReusableAgentState::Stopping,
        AgentStatus::Stopped => ReusableAgentState::Stopped,
        AgentStatus::Restarting => ReusableAgentState::Restarting,
        AgentStatus::Deleting => ReusableAgentState::Deleting,
        AgentStatus::Deleted => ReusableAgentState::Deleted,
        AgentStatus::Failed => ReusableAgentState::Failed,
    };
    if !reusable_agent_lifecycle(
        state,
        agent
            .ready_at
            .as_deref()
            .map(|value| seconds_from_rfc3339(value).is_some()),
        agent.failure.is_some(),
        agent.stopped_at.is_some(),
        agent.stop_reason.is_some(),
        agent.deleted_at.is_some(),
    ) {
        return Err(corrupt("matching Agent has an invalid lifecycle"));
    }
    Ok(())
}

fn trigger_origin_matches(
    origin: &AgentOrigin,
    expected: &TriggerId,
) -> Result<bool, LaunchResolutionError> {
    let observed = match origin {
        AgentOrigin::Trigger {
            trigger_id,
            launch_id,
        } => Some((
            trigger_id.as_str(),
            valid_origin_id_observation(
                !launch_id.trim().is_empty(),
                launch_id.len(),
                launch_id.chars().any(char::is_control),
            ),
        )),
        AgentOrigin::Manual
        | AgentOrigin::Lifecycle { .. }
        | AgentOrigin::WorkspaceProfile { .. } => None,
    };
    trigger_origin_match(expected.as_str(), observed).map_err(corrupt)
}

pub fn query_error(context: &str, error: SandboxStoreError) -> LaunchResolutionError {
    match error {
        SandboxStoreError::Unavailable(detail) => {
            LaunchResolutionError::Unavailable(format!("{context}: {detail}"))
        }
        SandboxStoreError::Corrupt(detail) => {
            LaunchResolutionError::Corrupt(format!("{context}: {detail}"))
        }
        error => LaunchResolutionError::Corrupt(format!("{context} failed unexpectedly: {error}")),
    }
}

fn corrupt(detail: &str) -> LaunchResolutionError {
    LaunchResolutionError::Corrupt(detail.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: &str = "2026-09-05T00:00:00Z";
    const LATER: &str = "2026-09-05T00:01:00Z";

    #[test]
    fn newest_rank_uses_creation_time_then_id() {
        let mut newest = None;
        rank_newest(&mut newest, LATER.into(), "a".into(), "later-a", "test").unwrap();
        rank_newest(&mut newest, NOW.into(), "z".into(), "older-z", "test").unwrap();
        rank_newest(&mut newest, LATER.into(), "b".into(), "later-b", "test").unwrap();
        assert_eq!(newest.unwrap().value, "later-b");

        let mut invalid = None;
        assert!(rank_newest(&mut invalid, "later".into(), "c".into(), (), "test").is_err());
    }

    #[test]
    fn page_order_and_cursor_are_fail_closed() {
        assert!(validate_page_order(&["a", "b"], Some("b"), None, "test").is_ok());
        assert!(validate_page_order(&["b"], None, Some("a"), "test").is_ok());
        assert!(validate_page_order(&["b", "a"], None, None, "test").is_err());
        assert!(validate_page_order(&["a"], None, Some("a"), "test").is_err());
        assert!(validate_page_order(&["a"], Some("different"), None, "test").is_err());
        assert!(validate_page_order(&[], Some("a"), None, "test").is_err());
        let oversized = vec!["a"; usize::from(MAX_PAGE_SIZE) + 1];
        assert!(validate_page_order(&oversized, None, None, "test").is_err());
    }

    #[test]
    fn resource_ids_and_store_errors_fail_closed() {
        assert!(validate_resource_id("sbx_valid", "sbx_", "Sandbox").is_ok());
        assert!(validate_resource_id("invalid", "sbx_", "Sandbox").is_err());
        assert!(validate_resource_id("wks_", "wks_", "Workspace").is_err());

        assert_eq!(
            query_error("query", SandboxStoreError::Unavailable("offline".into())),
            LaunchResolutionError::Unavailable("query: offline".into())
        );
        assert_eq!(
            query_error("query", SandboxStoreError::Corrupt("broken".into())),
            LaunchResolutionError::Corrupt("query: broken".into())
        );
        assert!(matches!(
            query_error("query", SandboxStoreError::NotFound),
            LaunchResolutionError::Corrupt(_)
        ));
    }

    #[test]
    fn trigger_origin_is_exact_and_validated() {
        let expected = TriggerId("trg_expected".into());
        assert!(trigger_origin_matches(
            &AgentOrigin::Trigger {
                trigger_id: expected.as_str().into(),
                launch_id: "lch_prior".into(),
            },
            &expected,
        )
        .unwrap());
        assert!(!trigger_origin_matches(&AgentOrigin::Manual, &expected).unwrap());
        assert!(!trigger_origin_matches(
            &AgentOrigin::Trigger {
                trigger_id: "trg_other".into(),
                launch_id: String::new(),
            },
            &expected,
        )
        .unwrap());
        assert!(trigger_origin_matches(
            &AgentOrigin::Trigger {
                trigger_id: expected.as_str().into(),
                launch_id: String::new(),
            },
            &expected,
        )
        .is_err());
    }
}
