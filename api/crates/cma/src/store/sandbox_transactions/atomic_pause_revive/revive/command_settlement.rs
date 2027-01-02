use cma_core_store::retained_provider_readback::revive_forward_companions::{
    forward_revive_command, ForwardReviveCommand,
};
use mongodb::{bson::Document, ClientSession};

use super::super::{command_apply_error, conflict};
use crate::store::{sandbox_mongo::MongoSandboxStore, sandbox_transactions::ApplyError};

impl MongoSandboxStore {
    pub(super) async fn settle_published_revive_commands(
        &self,
        session: &mut ClientSession,
        ctx: &crate::sandbox::worker::fenced_timeout::OperationContext,
        agents: &[layer2_core::sandbox::store::SandboxLifecycleAgentMutation],
        appended_at: &str,
        parent: &Document,
    ) -> Result<(), ApplyError> {
        use crate::store::agent_commands::binding::{
            CommandReviveOperation, ReviveSettlement, ReviveTriggerOutcome,
        };
        use layer2_core::sandbox::agent_io::{CommandFailure, CommandFailureCode};
        use layer2_core::sandbox::SandboxStatus;

        self.settle_revive_trigger(
            session,
            CommandReviveOperation {
                sandbox_id: &ctx.sandbox_id,
                op_id: &ctx.lease.op_id,
                op_fence: ctx.lease.op_fence,
            },
            parent,
            ReviveTriggerOutcome::Published(appended_at),
        )
        .await
        .map_err(command_apply_error)?;

        for change in agents {
            let child = &change.agent;
            let outcome = match forward_revive_command(
                child.status,
                appended_at,
                CommandFailureCode::AgentUnavailable,
                conflict(),
            ) {
                ForwardReviveCommand::Runnable => ReviveSettlement::Runnable,
                ForwardReviveCommand::Failed { code, at } => ReviveSettlement::Failed(CommandFailure {
                    code,
                    at: at.to_owned(),
                }),
                ForwardReviveCommand::Refused(error) => return Err(error),
            };
            self.settle_revive(
                session,
                CommandReviveOperation {
                    sandbox_id: &ctx.sandbox_id,
                    op_id: &ctx.lease.op_id,
                    op_fence: ctx.lease.op_fence,
                },
                &child.id,
                SandboxStatus::Active,
                outcome,
            )
            .await
            .map_err(command_apply_error)?;
        }
        Ok(())
    }
}
