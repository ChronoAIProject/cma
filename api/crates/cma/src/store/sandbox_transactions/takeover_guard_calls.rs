//! The issuance, credential and debt records that Core Store compares a lost credential with.

use cma_core_store::credential_issuance::admission::mint_intent;
use cma_core_store::sandbox_transactions::launch_repair_receipt::GuardRead;
use cma_core_store::sandbox_transactions::sandbox_save::PutMintGuard;
use cma_core_store::sandbox_transactions::takeover_guards::{recorded, MintRecords};
use mongodb::{bson::Document, ClientSession};

use super::*;
use crate::store::outbox_debts::{DebtResource, DebtWriter, GuardRef, Origin, WriterError};
use crate::store::sandbox_credentials::{
    credential_id, issuance, issuance_record, SANDBOX_CREDENTIALS,
};

pub(super) const MINTS: MintRecords<MongoSandboxStore> = MintRecords {
    issuances: issuance::COLLECTION,
    credentials: SANDBOX_CREDENTIALS,
    credential_id,
    issuance: |row| issuance_record::decode(row).ok().as_ref().map(mint_intent),
    guard: |store, session, guard| {
        Box::pin(async move { launch_guard_read(store, session, &stored_guard(guard)).await })
    },
};

/// Read one exact guard for a check that must not go on without it.
pub(super) async fn launch_guard_read(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    guard: &GuardRef,
) -> GuardRead {
    guard_read(store.outbox_debts().read_guard(session, guard).await)
}

/// Only a driver error may be read again. Every other answer refuses the guard.
fn guard_read(answer: Result<Document, WriterError>) -> GuardRead {
    match answer {
        Ok(row) => GuardRead::Stored(row),
        Err(WriterError::Mongo(error)) => GuardRead::Driver(error),
        Err(
            WriterError::Invalid(_)
            | WriterError::StaleFence
            | WriterError::Superseded
            | WriterError::Missing
            | WriterError::DuplicateConflict,
        ) => GuardRead::Refused,
    }
}

/// Place the guard in the transaction of the repair.
pub(super) const PLACE_GUARD: PutMintGuard<MongoSandboxStore, GuardRef> =
    |store, session, guard, admitted_at_ms| {
        Box::pin(async move {
            let guard = stored_guard(guard);
            store
                .outbox_debts()
                .put_guard(session, &guard.origin, &guard.mint_key, admitted_at_ms)
                .await
                .map_err(|error| match error {
                    WriterError::Mongo(error) => ApplyError::Driver(error),
                    error => ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())),
                })
        })
    };

pub(in crate::store) fn stored_guard(guard: recorded::GuardRef) -> GuardRef {
    let origin = guard.origin;
    GuardRef {
        debt_key: guard.debt_key,
        mint_key: guard.mint_key,
        origin: Origin {
            resource: match origin.resource {
                recorded::DebtResource::Sandbox(id) => DebtResource::Sandbox(id),
                recorded::DebtResource::Workspace(id) => DebtResource::Workspace(id),
                recorded::DebtResource::Agent(id) => DebtResource::Agent(id),
            },
            sandbox_id: origin.sandbox_id,
            owner_id: origin.owner_id,
            op_id: origin.op_id,
            op_fence: origin.op_fence,
            write_fence: origin.write_fence,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer2_core::{AgentId, SandboxId, SubjectId, WorkspaceId};
    use mongodb::bson::doc;

    #[test]
    fn only_a_driver_error_keeps_a_guard_read_open() {
        let row = doc! { "status": "guard_pending" };
        assert!(matches!(guard_read(Ok(row.clone())), GuardRead::Stored(read) if read == row));
        let driver = mongodb::error::Error::custom("connection closed");
        assert!(matches!(
            guard_read(Err(WriterError::Mongo(driver))),
            GuardRead::Driver(_)
        ));
        for refused in [
            WriterError::Invalid("payload"),
            WriterError::StaleFence,
            WriterError::Superseded,
            WriterError::Missing,
            WriterError::DuplicateConflict,
        ] {
            let name = refused.to_string();
            assert!(
                matches!(guard_read(Err(refused)), GuardRead::Refused),
                "{name}"
            );
        }
    }

    #[test]
    fn a_guard_keeps_its_resource_and_both_fences() {
        use recorded::DebtResource as Recorded;
        let sandbox = SandboxId("sbx_fixture".into());
        let workspace = WorkspaceId("wks_fixture".into());
        let agent = AgentId("agt_fixture".into());
        let mint_key = layer2_core::DeterministicKeyTree::new("sbx_fixture", "create", 3)
            .credential_issuance_key();
        for (named, resource) in [
            (
                Recorded::Sandbox(sandbox.clone()),
                DebtResource::Sandbox(sandbox.clone()),
            ),
            (
                Recorded::Workspace(workspace.clone()),
                DebtResource::Workspace(workspace),
            ),
            (Recorded::Agent(agent.clone()), DebtResource::Agent(agent)),
        ] {
            let guard = recorded::GuardRef {
                debt_key: "debt".into(),
                mint_key: mint_key.clone(),
                origin: recorded::Origin {
                    resource: named,
                    sandbox_id: sandbox.clone(),
                    owner_id: SubjectId("owner".into()),
                    op_id: "create".into(),
                    op_fence: 3,
                    write_fence: 5,
                },
            };
            assert_eq!(
                stored_guard(guard),
                GuardRef {
                    debt_key: "debt".into(),
                    mint_key: mint_key.clone(),
                    origin: Origin {
                        resource,
                        sandbox_id: sandbox.clone(),
                        owner_id: SubjectId("owner".into()),
                        op_id: "create".into(),
                        op_fence: 3,
                        write_fence: 5,
                    },
                }
            );
        }
    }
}
