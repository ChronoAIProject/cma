//! The steps of a Pause that belong to other owners of this store.

use cma_core_store::sandbox_transactions::pause_outcome::{CancelledPause, PauseOutcomeCalls};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Sandbox;

use super::agents::{agent_calls, AuditedLog};
use super::command_apply_error;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, QuiescenceProof, RollbackCause,
};
use crate::store::agent_commands::binding::PauseAdmission;
use crate::store::mongo_read_telemetry::Read;
use crate::store::sandbox_events::{append_after_revision_in_transaction, append_in_transaction};
use crate::store::sandbox_mongo::MongoSandboxStore;
use crate::store::sandbox_transactions::{stage_notice, ApplyError};

fn outcome_calls() -> PauseOutcomeCalls<MongoSandboxStore, AuditedLog> {
    PauseOutcomeCalls {
        agents: agent_calls(),
        release_commands: |store, session, sandbox_id, lease| {
            Box::pin(async move {
                store
                    .release_cancelled_pause(session, PauseAdmission { sandbox_id, lease })
                    .await
                    .map_err(command_apply_error)
            })
        },
        append_event: |store, session, sandbox, at, event| {
            Box::pin(async move {
                append_in_transaction(store, session, sandbox, at, event)
                    .await
                    .map_err(ApplyError::from)
            })
        },
        append_metered: |store, session, sandbox, at, event, previous_revision| {
            Box::pin(async move {
                append_after_revision_in_transaction(
                    store,
                    session,
                    sandbox,
                    at,
                    event,
                    previous_revision,
                )
                .await
                .map_err(ApplyError::from)
            })
        },
        stage_notice,
        wake: |store, has_commands| {
            if let Some(wake) = store
                .agent_command_admitted
                .as_ref()
                .filter(|_| has_commands)
            {
                wake.notify_one();
            }
            store.agent_parent_ready.notify_waiters();
        },
    }
}

impl MongoSandboxStore {
    pub(crate) async fn publish_retained_pause_cancellation(
        &self,
        ctx: &OperationContext,
        proof: QuiescenceProof,
        cause: RollbackCause,
        at: &str,
        prepare: impl FnOnce(&Sandbox) -> Result<Sandbox, SandboxStoreError>,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let cancelled = CancelledPause {
            ctx,
            proof,
            cause,
            at,
        };
        self.core()
            .publish_retained_pause_cancellation(self, cancelled, prepare, &outcome_calls())
            .await
    }

    pub(crate) async fn publish_retained_pause(
        &self,
        ctx: &OperationContext,
        proof_sha256: &str,
        prepare: impl FnOnce(&Sandbox) -> Result<Sandbox, SandboxStoreError>,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        self.core()
            .publish_retained_pause(
                self,
                (ctx, proof_sha256),
                Read::find,
                prepare,
                &outcome_calls(),
            )
            .await
    }
}
