//! The steps of a Revive rollback that belong to other owners of this store.

use cma_core_store::sandbox_transactions::revive_rollback::{ReviveRollback, ReviveRollbackCalls};
use layer2_core::sandbox::agent_io::CommandFailure;

use super::{command_apply_error, command_revive, conflict, corrupt};
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, QuiescenceProof, RollbackCause,
};
use crate::store::agent_commands::binding::{ReviveSettlement, ReviveTriggerOutcome};
use crate::store::outbox_debts::{
    CredentialTarget, DebtResource, DebtWriter, Origin, PendingIntent, WriterError,
};
use crate::store::sandbox_events::append_in_transaction;
use crate::store::sandbox_mongo::MongoSandboxStore;
use crate::store::sandbox_transactions::{ApplyError, ReviveIssuanceDisposition};
use crate::store::sandboxes::sandbox_replacement_fields;
use crate::store::MongoSandboxCredentialStore;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxStatus};

impl MongoSandboxStore {
    pub(crate) async fn publish_rolled_back_revive(
        &self,
        custody: &MongoSandboxCredentialStore,
        ctx: &OperationContext,
        (proof, cause): (QuiescenceProof, RollbackCause),
        failure: CommandFailure,
        proof_sha256: &str,
        prepare: impl FnOnce(&Sandbox) -> Result<Sandbox, SandboxStoreError>,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let rollback = ReviveRollback {
            proof,
            cause,
            failure,
            proof_sha256,
        };
        self.core()
            .publish_rolled_back_revive((self, custody), ctx, rollback, prepare, &rollback_calls())
            .await
    }
}

fn rollback_calls(
) -> ReviveRollbackCalls<MongoSandboxStore, MongoSandboxCredentialStore, CredentialTarget> {
    ReviveRollbackCalls {
        encode: sandbox_replacement_fields,
        issued: |custody, session, sandbox, ctx, generation| {
            Box::pin(async move {
                custody
                    .revive_issuance_for_rollback(session, sandbox, ctx, generation)
                    .await
                    .map(issued_target)
            })
        },
        revoke: |store, session, ctx, sandbox, target, now_ms| {
            Box::pin(async move {
                let origin = Origin {
                    resource: DebtResource::Sandbox(sandbox.id.clone()),
                    sandbox_id: sandbox.id.clone(),
                    owner_id: sandbox.owner.clone(),
                    op_id: ctx.lease.op_id.clone(),
                    op_fence: ctx.lease.originating_fence(),
                    write_fence: ctx.lease.op_fence,
                };
                let intent = PendingIntent::CredentialRevoke(vec![target]);
                store
                    .outbox_debts()
                    .upsert_pending(session, &origin, &[intent], now_ms)
                    .await
                    .map_err(|error| match error {
                        WriterError::Mongo(error) => ApplyError::Driver(error),
                        WriterError::StaleFence | WriterError::Superseded => conflict(),
                        error => corrupt(error.to_string()),
                    })?;
                Ok(())
            })
        },
        fail_trigger: |store, session, revive, parent, failure| {
            Box::pin(async move {
                store
                    .settle_revive_trigger(
                        session,
                        command_revive(revive),
                        parent,
                        ReviveTriggerOutcome::RolledBack(failure),
                    )
                    .await
                    .map_err(command_apply_error)
            })
        },
        fail_agent: |store, session, revive, agent, failure| {
            Box::pin(async move {
                store
                    .settle_revive(
                        session,
                        command_revive(revive),
                        agent,
                        SandboxStatus::Paused,
                        ReviveSettlement::Failed(failure.clone()),
                    )
                    .await
                    .map(|_| ())
                    .map_err(command_apply_error)
            })
        },
        append_event: |store, session, sandbox_id, at, kind| {
            Box::pin(async move {
                append_in_transaction(store, session, sandbox_id, at, kind)
                    .await
                    .map_err(ApplyError::from)
            })
        },
        wake: |store| {
            if let Some(wake) = &store.agent_command_admitted {
                wake.notify_one();
            }
            store.sandbox_admitted.notify_one();
        },
    }
}

fn issued_target(issuance: ReviveIssuanceDisposition) -> Option<CredentialTarget> {
    match issuance {
        ReviveIssuanceDisposition::NoDispatch => None,
        ReviveIssuanceDisposition::Accepted {
            provider_identity,
            provider_key_id,
        } => Some(CredentialTarget::Key {
            provider_identity,
            provider_key_id,
        }),
        ReviveIssuanceDisposition::Unknown {
            mint_op_id,
            provider_identity,
            request_digest,
        } => Some(CredentialTarget::Mint {
            mint_op_id,
            provider_identity,
            request_digest,
        }),
    }
}
