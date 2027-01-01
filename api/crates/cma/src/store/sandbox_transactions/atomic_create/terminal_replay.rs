//! The Create rollback commit entry point. Tests record the exact inputs of
//! each applied commit so they can replay the identical publication.
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, QuiescenceProof, RollbackCause,
};
use crate::sandbox::worker::native_create::CreateRollbackReceipt;
use crate::store::sandbox_mongo::MongoSandboxStore;
use cma_core_store::create_rollback::create_terminal::CreateEndCalls;
use cma_core_store::create_rollback::terminal_receipt::RollbackRecordDecoder;
use layer2_core::sandbox::SandboxStoreError;

#[path = "terminal/children.rs"]
mod children;

#[cfg(test)]
#[path = "terminal"]
mod replay {
    #[path = "unknown_commit_tests.rs"]
    mod tests;
}

impl MongoSandboxStore {
    /// Commit rollback only after a qualified provider absence proof.
    pub(crate) async fn commit_create_rollback(
        &self,
        ctx: &OperationContext,
        proof: QuiescenceProof,
        cause: RollbackCause,
        receipt: CreateRollbackReceipt,
        at: &str,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        #[cfg(test)]
        let entry = crate::sandbox::worker::native_create::CommittedCreateRollback {
            ctx: ctx.clone(),
            proof: proof.clone(),
            cause,
            receipt: receipt.clone(),
            at: at.to_owned(),
        };
        let result = self
            .core()
            .end_create_rollback(self, ctx, (proof, cause), receipt, at, end_calls())
            .await;
        #[cfg(test)]
        if matches!(result, Ok(Confirmed::Applied(()))) {
            entry.applied();
        }
        result
    }
}

/// The application decoders of a terminal Create row.
fn rollback_records() -> RollbackRecordDecoder {
    RollbackRecordDecoder {
        require_schema: crate::store::work_schema::require,
        read_lease: crate::store::work_schema::sandbox_operation_lease,
    }
}

/// The steps of an ended Create that belong to other owners of this store.
fn end_calls() -> CreateEndCalls<MongoSandboxStore> {
    CreateEndCalls {
        decode: crate::store::sandboxes::read_sandbox,
        encode: crate::store::sandboxes::sandbox_replacement_fields,
        decode_agent: crate::store::agents::read_agent,
        ended_row: rollback_records(),
        settled_operation_field: crate::store::agent_failure_pacing::ownership::SETTLED_OPERATION,
        fail_workspace: |store, scope, stored, end| {
            #[cfg(test)]
            record_settled_digest(stored, end);
            Box::pin(store.fail_cold_workspace(scope, stored, &end.failed, end.at()))
        },
        record_debts: |store, session, failed, ctx| {
            Box::pin(super::record_create_rollback_debts(
                store,
                session,
                failed,
                ctx,
                mongodb::bson::DateTime::now().timestamp_millis(),
            ))
        },
        append_event: |store, session, sandbox, at, kind| {
            Box::pin(async move {
                Ok(crate::store::sandbox_events::append_in_transaction(
                    store, session, sandbox, at, kind,
                )
                .await?)
            })
        },
        record_usage: |store, session, event, revision| {
            Box::pin(async move {
                crate::store::sandbox_usage::lifecycle_event(store, session, event, Some(revision))
                    .await?;
                Ok(())
            })
        },
        notify: MongoSandboxStore::notify_outbox_committed,
    }
}

/// Keep what the receipt digest of a cold Create covered.
#[cfg(test)]
fn record_settled_digest(
    stored: &mongodb::bson::Document,
    end: &cma_core_store::create_rollback::create_terminal::EndedCreate<'_>,
) {
    let fields = end
        .fields(crate::store::sandboxes::sandbox_replacement_fields)
        .expect("the published fields encode again");
    let companions = end.companions().expect("the companions encode again");
    crate::sandbox::worker::native_create::SettledCreateRollbackDigest::record(
        &end.parent.id,
        &(mongodb::bson::doc! {"$set": fields}, companions),
        stored,
    );
}
