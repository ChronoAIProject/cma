use super::*;
use crate::resource_access::{ResourceAccessSnapshot, ResourceOwner};
use crate::sandbox::{
    agent_access_tool::{AgentAccessRequester, AgentAccessToolAuthenticator},
    agent_environment::computer_recovery::{digest, ComputerRecoveryBrowserProbe, ComputerRecoveryPlan, Facts, OwnerPermission},
    agent_environment::{AgentEnvironment, EnvironmentAvailability as Availability},
    task_experience::TaskExperienceCapability::{BrowserTakeover, DesktopEnable},
};
use std::time::Duration;
use tokio::time::{timeout_at, Instant};

const BUDGET: Duration = Duration::from_secs(10);
const PROBE_BUDGET: Duration = Duration::from_secs(2);
const RETRY_DELAY: Duration = Duration::from_secs(2);

impl AgentFileService {
    pub fn with_computer_recovery(
        mut self: Arc<Self>,
        enabled: bool,
        desktop_admitted: bool,
    ) -> Arc<Self> {
        let service =
            Arc::get_mut(&mut self).expect("configure recovery before sharing file service");
        service.computer_recovery = enabled;
        service.recovery_desktop_admitted = desktop_admitted;
        self
    }

    pub async fn describe_computer_for_user(
        &self,
        caller: &crate::Caller,
        context: Option<&CallerContext>,
        credential: Option<&str>,
        id: &AgentId,
        browser: &dyn ComputerRecoveryBrowserProbe,
    ) -> Result<Option<ComputerRecoveryPlan>, AgentFileError> {
        if !self.computer_recovery {
            return Ok(None);
        }
        let target = ResourceTarget::Agent {
            agent_id: id.clone(),
        };
        let deadline = Instant::now() + BUDGET;
        timeout_at(deadline, async {
            let authorized = self
                .authorize(
                    caller,
                    context,
                    credential,
                    id,
                    ResourceCapability::ViewDetails,
                    AccessPurpose::Read,
                )
                .await?;
            let scope = authorized
                .snapshot
                .scope(&target)
                .map_err(ResourceAccessError::from)?;
            let personal = personal_owner(&scope.owner, &caller.subject)
                && authorized
                    .decision
                    .allows(ResourceCapability::ManageSharing);
            let authority = Authority {
                owner: personal,
                manual: personal && authorized.decision.allows(ResourceCapability::Interact),
                view: authorized.decision.allows(ResourceCapability::ViewHistory),
                subject: &caller.subject,
                scope: if personal { "owner" } else { "viewer" },
                credential_id: context
                    .map_or("personal", |context| &context.credential.credential_id),
                access_expiry: authorized.decision.revalidate_at,
            };
            let plan = self
                .project(&authorized.snapshot, id, &authority, deadline, browser)
                .await?;
            let current = self
                .access
                .current_read_snapshot(&authorized, &target, ResourceCapability::ViewDetails)
                .await?;
            if !same_binding(&authorized.snapshot, &current) {
                return Err(AgentFileError::Conflict);
            }
            if authority.view {
                authorized
                    .decision
                    .require(ResourceCapability::ViewHistory)
                    .map_err(ResourceAccessError::from)?;
            }
            Ok(Some(plan))
        })
        .await
        .unwrap_or(Err(AgentFileError::Unavailable))
    }

    pub async fn describe_computer_for_agent(
        &self,
        auth: &dyn AgentAccessToolAuthenticator,
        capability: &str,
        requester: &AgentAccessRequester,
        owner_authority: &dyn crate::sandbox::agent_environment::computer_recovery::ComputerRecoveryOwnerAuthority,
        browser: &dyn ComputerRecoveryBrowserProbe,
    ) -> Result<ComputerRecoveryPlan, AgentFileError> {
        let deadline = Instant::now() + BUDGET;
        timeout_at(deadline, async {
            let before = self.access.computer_recovery_snapshot(requester).await?;
            let permission = timeout_at(
                deadline.min(Instant::now() + PROBE_BUDGET),
                owner_authority.current_permission(&requester.owner),
            )
            .await
            .ok()
            .flatten();
            let authority = Authority {
                owner: permission.is_some(),
                manual: permission.is_some(),
                view: true,
                subject: &requester.owner,
                scope: "agent_owner",
                credential_id: permission
                    .as_ref()
                    .map_or("unverified", |value| &value.revision),
                access_expiry: permission.as_ref().map(|value| value.expires_at),
            };
            let plan = self
                .project(&before, &requester.agent_id, &authority, deadline, browser)
                .await?;
            if auth
                .authenticate(capability)
                .await
                .map_err(|_| AgentFileError::NotFound)?
                != *requester
                || !same_binding(
                    &before,
                    &self.access.computer_recovery_snapshot(requester).await?,
                )
            {
                return Err(AgentFileError::Conflict);
            }
            if let Some(permission) = permission {
                revalidate_owner(owner_authority, &requester.owner, &permission).await?;
            }
            Ok(plan)
        })
        .await
        .unwrap_or(Err(AgentFileError::Unavailable))
    }

    async fn project(
        &self,
        snapshot: &ResourceAccessSnapshot,
        id: &AgentId,
        authority: &Authority<'_>,
        deadline: Instant,
        browser: &dyn ComputerRecoveryBrowserProbe,
    ) -> Result<ComputerRecoveryPlan, AgentFileError> {
        let sandbox = &snapshot.lineage.sandbox;
        let agent = snapshot
            .lineage
            .agent
            .as_ref()
            .ok_or(AgentFileError::NotFound)?;
        let live = sandbox.status == SandboxStatus::Active
            && sandbox.in_flight_operation().is_none()
            && agent.status.is_live()
            && agent.requested_stop_reason.is_none();
        let desktop = self.recovery_desktop_admitted
            && live
            && authority.owner
            && sandbox.runtime.is_some()
            && crate::sandbox::desktop::has_desktop(agent, sandbox);
        let incarnation = AgentEnvironment::incarnation(id, sandbox);
        let end = authority
            .access_expiry
            .and_then(|expiry| expiry.duration_since(SystemTime::now()).ok())
            .map_or(deadline, |remaining| {
                deadline.min(Instant::now() + remaining)
            });
        // Reserve time for current authority readback even when the runtime stalls.
        let probe_end = end.checked_sub(Duration::from_secs(2)).unwrap_or(end);
        let (browser, control_writable, revalidate_at) = if live && authority.view {
            let read = || async {
                timeout_at(
                    probe_end.min(Instant::now() + PROBE_BUDGET),
                    browser.browser_feature(sandbox, id),
                )
                .await
                .ok()
                .map(|value| value.state)
            };
            let (observed, recheck) = observe_until_recheck(probe_end, read).await;
            let writable = if observed == Some(Availability::Available) && authority.owner {
                timeout_at(
                    probe_end.min(Instant::now() + PROBE_BUDGET),
                    browser.browser_control_feature(sandbox, id),
                )
                .await
                .ok()
                .and_then(Result::ok)
                .is_some_and(|control| control.state == Availability::Available && control.writable)
            } else {
                false
            };
            (
                observed,
                writable,
                recheck.then(|| crate::rfc3339_at(SystemTime::now() + RETRY_DELAY)),
            )
        } else {
            (Some(Availability::Forbidden), false, None)
        };
        let enable_policy = self
            .task_experience
            .allows(authority.subject, DesktopEnable);
        let takeover_policy = self
            .task_experience
            .allows(authority.subject, BrowserTakeover);
        let task_policy_revision = digest([u8::from(enable_policy), u8::from(takeover_policy)]);
        let permission_revision = snapshot.fence().policy_revision;
        let manual = authority.manual
            && live
            && agent.conversation.conversation_id.is_some()
            && matches!(
                agent.status,
                crate::sandbox::AgentStatus::Ready
                    | crate::sandbox::AgentStatus::Working
                    | crate::sandbox::AgentStatus::WaitingApproval
            );
        let (screen, control, enable, actions) = Facts {
            browser,
            control_writable,
            desktop,
            live,
            owner: authority.owner,
            enable_policy,
            takeover_policy,
            manual,
            incarnation: incarnation.as_deref(),
        }
        .actions();
        let observed_at = crate::rfc3339_at(SystemTime::now());
        let binding = digest(
            serde_json::to_vec(&(
                authority.subject,
                authority.scope,
                authority.credential_id,
                id,
                &agent.created_at,
                &agent.conversation.conversation_id,
                permission_revision,
                &task_policy_revision,
                &incarnation,
            ))
            .map_err(|_| AgentFileError::Unavailable)?,
        );
        if authority
            .access_expiry
            .is_some_and(|expiry| expiry <= SystemTime::now())
        {
            return Err(AgentFileError::Conflict);
        }
        tracing::debug!(schema_revision = 1, %binding, ?screen, ?control, ?enable,
            actions = ?actions.iter().map(|action| action.kind).collect::<Vec<_>>(),
            "Computer recovery observed");
        Ok(ComputerRecoveryPlan {
            schema_revision: 1,
            agent_id: id.to_string(),
            subject_scope: authority.scope,
            binding,
            permission_revision,
            task_policy_revision,
            runtime_incarnation: incarnation,
            observed_at,
            revalidate_at,
            access_revalidate_at: authority.access_expiry.map(crate::rfc3339_at),
            screen,
            control,
            enable,
            actions,
        })
    }
}

// The caller owns these futures, so expiry or cancellation drops the current read.
async fn observe_until_recheck<F, Read>(
    deadline: Instant,
    mut read: Read,
) -> (Option<Availability>, bool)
where
    F: std::future::Future<Output = Option<Availability>>,
    Read: FnMut() -> F,
{
    let first = timeout_at(deadline, read()).await.ok().flatten();
    let pending = first == Some(Availability::TemporarilyUnavailable);
    let wake = Instant::now() + RETRY_DELAY;
    if pending && wake < deadline {
        tokio::time::sleep_until(wake).await;
        (timeout_at(deadline, read()).await.ok().flatten(), true)
    } else {
        (first, pending)
    }
}

#[cfg(test)]
#[path = "deadline_tests.rs"]
mod deadline_tests;

struct Authority<'a> {
    owner: bool,
    manual: bool,
    view: bool,
    subject: &'a crate::SubjectId,
    scope: &'static str,
    credential_id: &'a str,
    access_expiry: Option<SystemTime>,
}

fn personal_owner(owner: &ResourceOwner, subject: &crate::SubjectId) -> bool {
    matches!(owner, ResourceOwner::Person { subject: owner } if owner == subject)
}

async fn revalidate_owner(
    authority: &dyn crate::sandbox::agent_environment::computer_recovery::ComputerRecoveryOwnerAuthority,
    owner: &crate::SubjectId,
    before: &OwnerPermission,
) -> Result<(), AgentFileError> {
    if before.expires_at <= SystemTime::now()
        || authority.current_permission(owner).await.as_ref() != Some(before)
    {
        return Err(AgentFileError::Conflict);
    }
    Ok(())
}

fn same_binding(before: &ResourceAccessSnapshot, current: &ResourceAccessSnapshot) -> bool {
    let sandbox = |value: &Sandbox| (value.status, value.in_flight_operation().is_some());
    let a = &before.lineage.sandbox;
    let b = &current.lineage.sandbox;
    before.fence() == current.fence()
        && sandbox(a) == sandbox(b)
        && a.runtime == b.runtime
        && a.credential == b.credential
        && before.shares == current.shares
        && before
            .lineage
            .agent
            .as_ref()
            .zip(current.lineage.agent.as_ref())
            .is_some_and(|(a, b)| {
                a.id == b.id
                    && a.created_at == b.created_at
                    && a.status == b.status
                    && a.requested_stop_reason == b.requested_stop_reason
                    && a.conversation.conversation_id == b.conversation.conversation_id
                    && a.conversation.runtime_generation == b.conversation.runtime_generation
            })
}
