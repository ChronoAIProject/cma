//! Resolve prepared profile sessions through the durable Launch that adopted them.

use std::collections::BTreeSet;

use layer2_core::sandbox::{Agent, AgentOrigin};
use layer2_core::Caller;

use crate::rules::{prepared_agent_action, PreparedAgentAction};

use super::{
    LaunchPageRequest, LaunchService, LaunchServiceError, PublicTrigger, MAX_LAUNCH_PAGE_SIZE,
};

const CROSSED_PREPARED_AGENT: &str = "Prepared Agent reuse crossed its durable Launch boundary";

impl LaunchService {
    // Open proof obligation — Select the newest eligible prepared Agent through its durable owner Launch. prepared_agent_action verifies crossed lineage refusal before eligibility. Async owner Launch pagination, duplicate/continuation guards and maximum selection across retained records need a sequence proof. Boundary: launch_service_cases::prepared_reuse::prepared_agent_reopens_via_its_launch_binding_and_keeps_original_provenance.
    pub(super) async fn newest_prepared_trigger_agent(
        &self,
        caller: &Caller,
        trigger: &PublicTrigger,
        mut newest: Option<Agent>,
    ) -> Result<Option<Agent>, LaunchServiceError> {
        let mut page = LaunchPageRequest {
            trigger: Some(trigger.trigger_id.clone()),
            limit: MAX_LAUNCH_PAGE_SIZE,
            ..Default::default()
        };
        let mut agents = BTreeSet::new();
        let mut cursors = BTreeSet::new();
        loop {
            let rows = self
                .launches
                .list_launches(&caller.subject, &page)
                .await
                .map_err(super::launch_service_support::store_error)?;
            for launch in rows.items {
                if launch.owner != caller.subject || launch.trigger_id != trigger.trigger_id {
                    return Err(LaunchServiceError::Corrupt(CROSSED_PREPARED_AGENT.into()));
                }
                let Some(id) = launch.resolution.agent.id() else {
                    continue;
                };
                if !agents.insert(id.clone()) {
                    continue;
                }
                let Some(agent) = self
                    .contexts
                    .owned_agent(&caller.subject, id)
                    .await
                    .map_err(|error| LaunchServiceError::Unavailable(error.to_string()))?
                else {
                    continue;
                };
                match prepared_agent_action(
                    launch.resolved_agent_matches(&agent),
                    agent.status.is_live(),
                    matches!(agent.origin, AgentOrigin::WorkspaceProfile { .. }),
                    agent.work.warm_conversation_id.is_some(),
                ) {
                    PreparedAgentAction::RefuseLineage => {
                        return Err(LaunchServiceError::Corrupt(CROSSED_PREPARED_AGENT.into()))
                    }
                    PreparedAgentAction::Skip => continue,
                    PreparedAgentAction::ValidateConversation => {}
                }
                agent
                    .validate_conversation()
                    .map_err(|_| LaunchServiceError::Corrupt(CROSSED_PREPARED_AGENT.into()))?;
                if newest
                    .as_ref()
                    .is_none_or(|old| (&agent.created_at, &agent.id) > (&old.created_at, &old.id))
                {
                    newest = Some(agent);
                }
            }
            let Some(next) = rows.next else {
                return Ok(newest);
            };
            if !cursors.insert(next.clone()) {
                return Err(LaunchServiceError::Corrupt(CROSSED_PREPARED_AGENT.into()));
            }
            page.cursor = Some(next);
        }
    }
}
