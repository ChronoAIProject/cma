use cma_pools::member_custody::{
    machine_origin_proved, HomeStorage, MemberHome, MemberOwner, PreparedMachine, RetainedMachine,
};
use layer2_core::sandbox::{Sandbox, SandboxHome, SandboxStoreError};
use mongodb::{bson::doc, ClientSession};

use super::{read, MongoSandboxStore};
use crate::store::sandbox_events::TransactionEventError::{self, Domain, Driver};

// formal: blocked — Accept a Machine only with the record of the prepared member that it came from. | mongodb::ClientSession, BSON and the Layer 2 equality of the profile and the claim request | cma_pools::member_custody::machine_origin_proved decides. A Sandbox without such a record has nothing to prove. | store::native_prepared::tests::machine_origin_tests::managed_machine_origin_uses_the_exact_creation_and_native_home
pub(in crate::store) async fn verify_machine_origin(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
    operation_id: &str,
    session: &mut ClientSession,
) -> Result<(), TransactionEventError> {
    let Some(document) = store
        .native_prepared
        .find_one(doc! {"_id": sandbox.id.as_str()})
        .session(&mut *session)
        .await
        .map_err(Driver)?
    else {
        return Ok(());
    };
    let record = read(&document).map_err(Domain)?;
    let homes = (
        record.payload.home.as_deref(),
        sandbox.lifecycle.home.as_deref(),
    );
    let claims = (
        homes.0.and_then(|home| home.retained_native_claim()),
        homes.1.and_then(|home| home.retained_native_claim()),
    );
    let owned = record.ownership.as_ref();
    let proved = machine_origin_proved(
        &PreparedMachine {
            id: record.payload.id.as_str(),
            state: record.payload.state,
            machine: record.plan.machine(),
            owner: owned.map(|owned| MemberOwner {
                operation: &owned.operation_id,
                owner: owned.owner.as_str(),
            }),
            home: homes.0.map(member_home),
        },
        &RetainedMachine {
            id: sandbox.id.as_str(),
            operation: operation_id,
            owner: sandbox.owner.as_str(),
            home: homes.1.map(member_home),
        },
        owned.is_some_and(|owned| owned.sandbox == sandbox.profile),
        matches!(claims, (Some(old), Some(current)) if old.request == current.request),
    );
    if proved {
        Ok(())
    } else {
        Err(Domain(SandboxStoreError::InvalidTransaction(
            "prepared Machine ownership is unproved",
        )))
    }
}

// formal: no decision — Borrow the volume, the storage and the retained claim of a Home.
fn member_home(home: &SandboxHome) -> MemberHome<'_> {
    MemberHome {
        volume: &home.request.volume_id,
        storage: home.receipt.as_ref().map(|receipt| HomeStorage {
            reference: &receipt.storage_reference,
            generation: &receipt.storage_generation,
        }),
        claim: home.retained_native_claim().map(|claim| claim.uid.as_str()),
    }
}
