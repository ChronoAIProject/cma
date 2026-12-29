use std::sync::Arc;

use crate::rest::{agents::agent_router, agents_tests};
use layer2_core::{
    sandbox::{
        store::{
            AgentRestartAcceptance, AgentRestartSource, AgentRuntimeLineage, AgentStopReceipt,
        },
        AgentRestartControl, AgentServiceError,
    },
    AgentId, Authorization, Caller, Capability, SandboxId, WorkspaceId, WorktreeId,
};

struct Restart {
    refusal: Option<AgentServiceError>,
}

#[async_trait::async_trait]
impl AgentRestartControl for Restart {
    async fn restart(
        &self,
        caller: &Caller,
        id: &AgentId,
        key: &str,
    ) -> Result<AgentRestartAcceptance, AgentServiceError> {
        if !caller.authorization.allows(Capability::UseOwnSandboxes) {
            return Err(AgentServiceError::Forbidden);
        }
        if caller.subject.as_str() != "owner-a" || id.as_str() != "agt_restart_contract" {
            return Err(AgentServiceError::NotFound);
        }
        assert_eq!(key, "owner-restart");
        if let Some(refusal) = &self.refusal {
            return Err(refusal.clone());
        }
        let at = "2026-09-05T00:00:00Z";
        Ok(AgentRestartAcceptance {
            operation_id: "restart-fixture".into(),
            agent_id: id.clone(),
            worktree_id: WorktreeId("wkt_restart_contract".into()),
            revision: 8,
            accepted_at: at.into(),
            next_incarnation: 2,
            predecessor_stop_operation: "stop-fixture".into(),
            source: Some(AgentRestartSource {
                qualified_runtime: None,
                conversation_id: "retained-conversation".into(),
                stop: AgentStopReceipt {
                    agent_id: id.clone(),
                    workspace_id: WorkspaceId("wks_route".into()),
                    runtime: AgentRuntimeLineage {
                        sandbox_id: SandboxId("sbx_route".into()),
                        generation: 1,
                        home_identity: "c".repeat(43),
                        boot_id: "d".repeat(32),
                    },
                    operation_id: "stop-fixture".into(),
                    originating_fence: 1,
                    completed_at: at.into(),
                },
                worktree_revision: 1,
                workspace_revision: 1,
                sandbox_revision: 1,
            }),
        })
    }
}

pub(super) async fn scenario(name: &str) -> Option<super::Scenario> {
    let mode = name.strip_prefix("owner_agent_restart_")?;
    let fixture = agents_tests::fixture().await;
    let state = if mode == "disabled" {
        fixture.state
    } else {
        fixture.state.with_owner_agent_restart(Arc::new(Restart {
            refusal: match mode {
                "runtime_unsupported" => Some(AgentServiceError::RestartRuntimeUnsupported),
                "turn_unsettled" => Some(AgentServiceError::RestartTurnUnsettled),
                _ => None,
            },
        }))
    };
    Some(super::Scenario {
        router: agent_router(state),
        subject: match mode {
            "anonymous" => None,
            "foreign" => Some("owner-b"),
            _ => Some("owner-a"),
        },
        authorization: if mode == "forbidden" {
            Authorization::none()
        } else {
            Authorization::new([Capability::UseOwnSandboxes])
        },
        symbols: Default::default(),
    })
}
