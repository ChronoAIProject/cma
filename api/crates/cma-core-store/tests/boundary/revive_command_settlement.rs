use super::retained_decisions::agent;
use super::retained_revive_readback::unreachable_session;
use super::unanswered_reads::mutation;
use cma_core_store::sandbox_transactions::revive_command_settlement::{
    settle_published_revive_commands, PublishedRevive, RevivedCommandWrites,
};
use cma_core_store::sandbox_transactions::revive_command_settlement_rules::{
    revived_agent_commands, RevivedAgentCommands,
};
use cma_core_store::sandbox_transactions::ApplyError;
use cma_sandbox_domain::status::AgentStatus;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::agent_io::{CommandFailure, CommandFailureCode};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::AgentId;
use mongodb::bson::{doc, Document};
use mongodb::ClientSession;
use std::sync::Mutex;

#[test]
fn only_a_ready_agent_may_run_its_commands() {
    for (status, commands) in [
        (AgentStatus::Ready, RevivedAgentCommands::Runnable),
        (AgentStatus::Failed, RevivedAgentCommands::Unavailable),
        (AgentStatus::Starting, RevivedAgentCommands::Refused),
        (AgentStatus::Working, RevivedAgentCommands::Refused),
        (AgentStatus::WaitingApproval, RevivedAgentCommands::Refused),
        (AgentStatus::Paused, RevivedAgentCommands::Refused),
        (AgentStatus::Stopping, RevivedAgentCommands::Refused),
        (AgentStatus::Stopped, RevivedAgentCommands::Refused),
        (AgentStatus::Restarting, RevivedAgentCommands::Refused),
        (AgentStatus::Deleting, RevivedAgentCommands::Refused),
        (AgentStatus::Deleted, RevivedAgentCommands::Refused),
    ] {
        assert_eq!(revived_agent_commands(status), commands, "{status:?}");
    }
}

/// Records each settlement. `refused` names the one that fails.
#[derive(Default)]
struct Settlements {
    done: Mutex<Vec<String>>,
    refused: Option<&'static str>,
}

impl Settlements {
    fn record(&self, name: &str) -> Result<(), ApplyError> {
        if self.refused == Some(name) {
            return Err(ApplyError::Domain(SandboxStoreError::SequenceConflict));
        }
        self.done.lock().unwrap().push(name.to_owned());
        Ok(())
    }
}

impl RevivedCommandWrites for Settlements {
    fn settle_trigger<'a>(
        &'a self,
        _session: &'a mut ClientSession,
        revive: PublishedRevive<'a>,
        parent: &'a Document,
        published_at: &'a str,
    ) -> BoxFuture<'a, Result<(), ApplyError>> {
        assert_eq!((revive.op_id, revive.op_fence), ("revive-a", 4));
        assert_eq!(parent, &doc! { "_id": "parent" });
        assert_eq!(published_at, "2026-09-05T00:30:02Z");
        Box::pin(async { self.record("trigger") })
    }

    fn settle_agent<'a>(
        &'a self,
        _session: &'a mut ClientSession,
        _revive: PublishedRevive<'a>,
        agent: &'a AgentId,
        failure: Option<CommandFailure>,
    ) -> BoxFuture<'a, Result<(), ApplyError>> {
        if let Some(failure) = &failure {
            assert_eq!(failure.code, CommandFailureCode::AgentUnavailable);
            assert_eq!(failure.at, "2026-09-05T00:30:02Z");
        }
        let failed = if failure.is_some() { "failed " } else { "" };
        Box::pin(async move { self.record(&format!("{failed}{}", agent.as_str())) })
    }
}

#[tokio::test]
async fn a_published_revive_settles_its_trigger_before_its_agents() {
    let (_, _, mut session) = unreachable_session().await;
    let published = mutation(
        [
            ("ready", AgentStatus::Ready),
            ("broken", AgentStatus::Failed),
            ("parked", AgentStatus::Paused),
            ("later", AgentStatus::Ready),
        ]
        .map(|(id, status)| {
            let mut agent = agent();
            agent.id.0 = id.into();
            agent.status = status;
            agent
        })
        .into(),
    );
    let revive = PublishedRevive {
        sandbox_id: &published.sandbox.id,
        op_id: "revive-a",
        op_fence: 4,
    };
    for (refused, done, conflict) in [
        (None, &["trigger", "ready", "failed broken"][..], true),
        (Some("trigger"), &[][..], false),
        (Some("ready"), &["trigger"][..], false),
    ] {
        let writes = Settlements {
            refused,
            ..Settlements::default()
        };
        let result = settle_published_revive_commands(
            &writes,
            &mut session,
            revive,
            &published,
            &doc! { "_id": "parent" },
        )
        .await;
        let expected = if conflict {
            SandboxStoreError::Conflict
        } else {
            SandboxStoreError::SequenceConflict
        };
        assert!(matches!(result, Err(ApplyError::Domain(error)) if error == expected));
        assert_eq!(*writes.done.lock().unwrap(), done);
    }
}
