use mongodb::{bson::Document, ClientSession};
use layer2_core::sandbox::SandboxStatus;

use super::super::{command_apply_error, conflict};
use crate::store::{sandbox_mongo::MongoSandboxStore, sandbox_transactions::ApplyError};

impl MongoSandboxStore {
    pub(super) async fn settle_published_revive_commands(
        &self,
        session: &mut ClientSession,
        ctx: &crate::sandbox::worker::fenced_timeout::OperationContext,
        mutation: &layer2_core::sandbox::store::SandboxLifecycleMutation,
        parent: &Document,
    ) -> Result<(), ApplyError> {
        use crate::store::agent_commands::binding::{
            CommandReviveOperation, ReviveSettlement, ReviveTriggerOutcome,
        };
        use layer2_core::sandbox::agent_io::{CommandFailure, CommandFailureCode};
        use layer2_core::sandbox::AgentStatus;

        self.settle_revive_trigger(
            session,
            CommandReviveOperation {
                sandbox_id: &ctx.sandbox_id,
                op_id: &ctx.lease.op_id,
                op_fence: ctx.lease.op_fence,
            },
            parent,
            ReviveTriggerOutcome::Published(&mutation.appended_at),
        )
        .await
        .map_err(command_apply_error)?;

        for change in &mutation.agents {
            let child = &change.agent;
            let outcome = match child.status {
                AgentStatus::Ready => ReviveSettlement::Runnable,
                AgentStatus::Failed => ReviveSettlement::Failed(CommandFailure {
                    code: CommandFailureCode::AgentUnavailable,
                    at: mutation.appended_at.clone(),
                }),
                _ => return Err(conflict()),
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
