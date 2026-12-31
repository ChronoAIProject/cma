//! Retire a prepared reservation's original Home through the existing durable outbox.

use bson::Document;
use cma_types::CompensationDebtKind;
use serde::de::DeserializeOwned;

use crate::{
    outbox_prepared_home_rules::{
        prepared_home_adopted, prepared_home_origin, prepared_home_reservation,
        prepared_home_settlement, prepared_home_update, PreparedAllocationFence,
        PreparedHomeOrigin, PreparedHomeSettlement,
    },
    outbox_settlement_rules::prepared_home_released,
    outbox_stored_fields::{same_identity, status, StoredFieldError},
};

pub struct PreparedSettlementWrite {
    pub kind: CompensationDebtKind,
    pub key: String,
    pub envelope: Document,
    pub settlement: Document,
}

#[async_trait::async_trait]
pub trait PreparedHomeReleasePort: Sync {
    type Error: Send;
    type Home: DeserializeOwned + Send + Sync;
    type Target: Send;
    type Transaction: Send;
    type InsertOutcome: Send;

    fn released(&self, home: &Self::Home) -> (bool, Option<bool>);
    fn target(&self, home: &Self::Home) -> Option<Self::Target>;
    async fn upsert(
        &self,
        tx: &mut Self::Transaction,
        origin: PreparedHomeOrigin<'_>,
        target: Self::Target,
        now_ms: i64,
    ) -> Result<Self::InsertOutcome, Self::Error>;
    fn prepare_settlement(
        &self,
        origin: PreparedHomeOrigin<'_>,
        target: Self::Target,
        now_ms: i64,
    ) -> Result<PreparedSettlementWrite, Self::Error>;
    async fn read_debt(
        &self,
        tx: &mut Self::Transaction,
        key: &str,
    ) -> Result<Option<Document>, Self::Error>;
    async fn settle_pending(
        &self,
        tx: &mut Self::Transaction,
        write: PreparedSettlementWrite,
    ) -> Result<u64, Self::Error>;
    async fn insert_settled(
        &self,
        tx: &mut Self::Transaction,
        write: PreparedSettlementWrite,
        now_ms: i64,
    ) -> Result<(), Self::Error>;
    async fn adopted(&self, sandbox: &str) -> Result<bool, Self::Error>;
    async fn reservation_state(&self, sandbox: &str) -> Result<Option<String>, Self::Error>;
    fn invalid_unreleased(&self) -> Self::Error;
    fn stored_field_error(&self, error: StoredFieldError) -> Self::Error;
    fn duplicate(&self) -> Self::Error;
    fn superseded(&self) -> Self::Error;
}

// formal: blocked — Read the same nested prepared Home with the BSON library and preserve its optional decode result. | outbox_prepared_home::prepared_home_admission_reads_only_the_original_home
pub fn read_prepared_home<H: DeserializeOwned>(row: &Document) -> Option<H> {
    let home = row
        .get_document("record")
        .ok()?
        .get_document("payload")
        .ok()?
        .get_document("home")
        .ok()?;
    bson::deserialize_from_document(home.clone()).ok()
}

// formal: blocked — Await the original pending write after the Home port selects prepared_home_target and prepared_home_origin supplies identity. | outbox_prepared_home::prepared_home_admission_reads_only_the_original_home
pub async fn upsert_prepared_home<P: PreparedHomeReleasePort>(
    port: &P,
    tx: &mut P::Transaction,
    sandbox: &str,
    home: &P::Home,
    now_ms: i64,
) -> Result<Option<P::InsertOutcome>, P::Error> {
    let Some(target) = port.target(home) else {
        return Ok(None);
    };
    port.upsert(tx, prepared_home_origin(sandbox), target, now_ms)
        .await
        .map(Some)
}

// formal: blocked — Decode the original BSON Home and await the pending write for a decoded value. | outbox_prepared_home::prepared_home_admission_reads_only_the_original_home
pub async fn upsert_prepared_home_from_doc<P: PreparedHomeReleasePort>(
    port: &P,
    tx: &mut P::Transaction,
    sandbox: &str,
    row: &Document,
    now_ms: i64,
) -> Result<Option<P::InsertOutcome>, P::Error> {
    let Some(home) = read_prepared_home::<P::Home>(row) else {
        return Ok(None);
    };
    upsert_prepared_home(port, tx, sandbox, &home, now_ms).await
}

// formal: blocked — Keep the original session, envelope and evidence for the read, update or insert. Calls prepared_home_released, prepared_home_settlement and prepared_home_update. | outbox_prepared_home::prepared_home_settlement_preserves_identity_and_write_order
pub async fn settle_prepared_home<P: PreparedHomeReleasePort>(
    port: &P,
    tx: &mut P::Transaction,
    sandbox: &str,
    home: &P::Home,
    now_ms: i64,
) -> Result<(), P::Error> {
    let (released, cleanup) = port.released(home);
    if !prepared_home_released(released, cleanup) {
        return Err(port.invalid_unreleased());
    }
    let Some(target) = port.target(home) else {
        return Ok(());
    };
    let write = port.prepare_settlement(prepared_home_origin(sandbox), target, now_ms)?;
    let observed = if let Some(existing) = port.read_debt(tx, &write.key).await? {
        if !same_identity(&existing, &write.envelope) {
            return Err(port.duplicate());
        }
        Some(status(&existing).map_err(|error| port.stored_field_error(error))?)
    } else {
        None
    };
    match prepared_home_settlement(observed) {
        PreparedHomeSettlement::Insert => port.insert_settled(tx, write, now_ms).await,
        PreparedHomeSettlement::AlreadySettled => Ok(()),
        PreparedHomeSettlement::UpdatePending => {
            if prepared_home_update(port.settle_pending(tx, write).await?) {
                Ok(())
            } else {
                Err(port.superseded())
            }
        }
        PreparedHomeSettlement::Superseded => Err(port.superseded()),
    }
}

// formal: blocked — Read adoption before reading the prepared reservation. Calls prepared_home_adopted and prepared_home_reservation. | outbox_prepared_home::prepared_home_adoption_precedes_the_allocation_fence
pub async fn prepared_home_allocation_fence<P: PreparedHomeReleasePort>(
    port: &P,
    sandbox: &str,
) -> Result<PreparedAllocationFence, P::Error> {
    if let Some(fence) = prepared_home_adopted(port.adopted(sandbox).await?) {
        return Ok(fence);
    }
    let state = port.reservation_state(sandbox).await?;
    Ok(prepared_home_reservation(state.as_deref()))
}
