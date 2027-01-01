//! The steps of a command revival that belong to other owners of this store.

use cma_core_store::sandbox_transactions::command_revival::{
    self, CommandRevivalCalls, CommandReviveStageCalls, RevivalReceipt,
};
use cma_core_store::sandbox_transactions::sandbox_save::SandboxSave;
use layer2_core::sandbox::agent_io::CommandRevivalAuthorization;
use layer2_core::sandbox::Sandbox;
use layer3_adapter::wire::v4::RetainedDirectoryTombstone;
use mongodb::ClientSession;

use super::*;
use crate::store::agent_commands::binding::{domain_error, CommandReviveOperation};
use crate::store::workspace_removal::TombstoneParent;
use crate::store::{agent_commands, resource_access};

impl MongoSandboxStore {
    pub(super) fn command_revival_member(
        &self,
        current: &Sandbox,
    ) -> Result<Option<String>, SandboxStoreError> {
        let routed = self.sandbox_admission_routing().is_some();
        command_revival::revival_member(current, routed, |id| self.sandbox_admission_member(id))
    }
}

// formal: blocked — async resource snapshot and Usage standing reads. A missing
// observation is resolved at the session gate after the command is requalified.
pub(super) async fn credit_preflight(
    store: &MongoSandboxStore,
    proof: &CommandRevivalAuthorization,
) -> Option<CreditPreflight> {
    store.credit_standing()?;
    let snapshot = proof.current_snapshot().await.ok()?;
    store
        .fresh_runtime_credit(&snapshot.lineage.sandbox.owner)
        .await
        .ok()
        .flatten()
}

pub(super) async fn fence(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    save: SandboxSave<'_>,
) -> Result<Option<RevivalReceipt>, ApplyError> {
    store
        .core()
        .fence_command_revival(store, session, save, revival_calls())
        .await
}

fn revival_calls() -> CommandRevivalCalls<MongoSandboxStore> {
    CommandRevivalCalls {
        fence_binding: |store, session, proof| {
            Box::pin(async move {
                store
                    .bindings
                    .conversation_authority(proof.binding_authority(), session)
                    .await?;
                Ok(())
            })
        },
        read_access: |store, session, proof| {
            Box::pin(async move {
                let target = proof.target();
                resource_access::read_execution_snapshot(store, &target, session)
                    .await
                    .map_err(|error| match error {
                        resource_access::ReadError::Driver(error) => ApplyError::Driver(error),
                        resource_access::ReadError::Domain(_) => {
                            ApplyError::Domain(SandboxStoreError::Conflict)
                        }
                    })
            })
        },
        is_routed: |store| store.sandbox_admission_routing().is_some(),
        placed_member: MongoSandboxStore::sandbox_admission_member,
        check_credit,
        append_audit: |store, session, audit| {
            Box::pin(async move {
                agent_commands::audit::append(store, audit, session)
                    .await
                    .map_err(command_error)
            })
        },
        ledger_error: domain_error,
    }
}

/// Stage the Revive of a command and park the command behind its lease.
pub(super) async fn stage(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    current: (&Sandbox, &mongodb::bson::Document),
    sandbox: &Sandbox,
    proof: &CommandRevivalAuthorization,
) -> Result<(), ApplyError> {
    command_revival::stage_command_revival(store, session, current, sandbox, proof, stage_calls())
        .await
}

fn stage_calls() -> CommandReviveStageCalls<MongoSandboxStore> {
    CommandReviveStageCalls {
        stage_revive: |store, session, (current, row), sandbox| {
            Box::pin(store.stage_command_revive(session, current, row, sandbox))
        },
        park_command: |store, session, (sandbox_id, lease), command| {
            Box::pin(async move {
                let operation = CommandReviveOperation {
                    sandbox_id,
                    op_id: &lease.op_id,
                    op_fence: lease.op_fence,
                };
                store
                    .park_revive_trigger(session, operation, command)
                    .await
                    .map_err(command_error)
            })
        },
    }
}

pub(super) fn command_error(error: agent_commands::ApplyError) -> ApplyError {
    command_revival::command_error(error, domain_error)
}

impl MongoSandboxStore {
    pub(in crate::store) async fn read_retained_reopen_tombstones(
        &self,
        session: &mut ClientSession,
        sandbox: &Sandbox,
        op_fence: u64,
    ) -> Result<Vec<RetainedDirectoryTombstone>, ApplyError> {
        let parent = TombstoneParent { sandbox, op_fence };
        self.read_dir_tombstones(session, &parent)
            .await
            .map(command_revival::requested_tombstones)
            .map_err(command_revival::tombstone_error)
    }

    pub(in crate::store) async fn clear_retained_reopen_tombstones(
        &self,
        session: &mut ClientSession,
        sandbox: &Sandbox,
        op_fence: u64,
        acknowledged: &[RetainedDirectoryTombstone],
    ) -> Result<(), ApplyError> {
        let parent = TombstoneParent { sandbox, op_fence };
        let removed = command_revival::acknowledged_tombstones(acknowledged);
        self.clear_dir_tombstones(session, &parent, &removed)
            .await
            .map_err(command_revival::tombstone_error)
    }
}
