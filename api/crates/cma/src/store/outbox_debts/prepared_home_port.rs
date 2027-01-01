//! Bind prepared Home release to the existing owner and MongoDB stores.

use layer2_core::{
    sandbox::SandboxHome, warm_pool::SYSTEM_WARM_POOL_OWNER_ID, SandboxId, SubjectId,
};
use layer3_adapter::provider_request_digest;
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession,
};

use super::*;
use cma_sandbox_ops::{
    outbox_prepared_home::{
        prepared_home_allocation_fence, read_prepared_home, settle_prepared_home,
        upsert_prepared_home, upsert_prepared_home_from_doc, PreparedHomeReleasePort,
        PreparedSettlementWrite,
    },
    outbox_prepared_home_rules::{
        prepared_home_target, PreparedAllocationFence, PreparedHomeNative, PreparedHomeOrigin,
        PreparedHomeReceipt,
    },
    outbox_stored_fields::StoredFieldError,
};

// formal: no decision — Retain the selected origin fields and the canonical system owner.
fn bind_prepared_origin(origin: PreparedHomeOrigin<'_>) -> Origin {
    let sandbox_id = SandboxId(origin.sandbox.to_owned());
    Origin {
        resource: DebtResource::Sandbox(sandbox_id.clone()),
        sandbox_id,
        owner_id: SubjectId::new(SYSTEM_WARM_POOL_OWNER_ID),
        op_id: origin.operation,
        op_fence: origin.admitted,
        write_fence: origin.write,
    }
}

#[cfg(test)]
fn prepared_home_release_origin(sandbox_id: &SandboxId) -> Origin {
    bind_prepared_origin(
        cma_sandbox_ops::outbox_prepared_home_rules::prepared_home_origin(sandbox_id.as_str()),
    )
}

// formal: no decision — Wrap the exact selected Home target for the existing caller.
pub(crate) fn prepared_home_release_intent(home: &SandboxHome) -> Option<PendingIntent> {
    bind_prepared_target(home).map(|target| PendingIntent::HomeStorageRelease(Box::new(target)))
}

// formal: no decision — Project the actual Home, native receipt and allocation fields for the proved selector.
fn bind_prepared_target(home: &SandboxHome) -> Option<HomeTarget> {
    let receipt = home.receipt.as_ref().map(|receipt| PreparedHomeReceipt {
        receipt,
        native: receipt
            .native_authority
            .as_ref()
            .map(|native| PreparedHomeNative {
                allocation: native.claim.sandbox_name.as_deref(),
                uid: &native.sandbox_uid,
            }),
    });
    prepared_home_target(&home.request, receipt).map(|target| HomeTarget {
        allocation_id: target.allocation.to_owned(),
        allocation_uid: target.uid.to_owned(),
        home: target.request.clone(),
        receipt: Some(target.receipt.clone()),
    })
}

// formal: no decision — Forward the original BSON Home decode.
pub(crate) fn prepared_home_from_doc(row: &Document) -> Option<SandboxHome> {
    read_prepared_home(row)
}

// formal: no decision — Render the original canonical settlement evidence.
fn settlement_evidence(debt_key: &str, target: &HomeTarget) -> Result<String, WriterError> {
    provider_request_digest(&("prepared_home_absent", debt_key, target))
        .map_err(|_| WriterError::Invalid("prepared home settlement evidence"))
}

impl OutboxDebtStore {
    // formal: no decision — Supply the original transaction, Sandbox, Home and clock.
    pub(crate) async fn upsert_prepared_home_release(
        &self,
        tx: &mut ClientSession,
        sandbox_id: &SandboxId,
        home: &SandboxHome,
        now_ms: i64,
    ) -> Result<Option<InsertOutcome>, WriterError> {
        upsert_prepared_home(&PreparedStore(self), tx, sandbox_id.as_str(), home, now_ms).await
    }

    // formal: no decision — Supply the original transaction, Sandbox, row and clock.
    pub(crate) async fn upsert_prepared_home_release_from_doc(
        &self,
        tx: &mut ClientSession,
        sandbox_id: &SandboxId,
        row: &Document,
        now_ms: i64,
    ) -> Result<Option<InsertOutcome>, WriterError> {
        upsert_prepared_home_from_doc(&PreparedStore(self), tx, sandbox_id.as_str(), row, now_ms)
            .await
    }

    // formal: no decision — Forward the same settlement transaction and released Home.
    pub(crate) async fn settle_prepared_home_release(
        &self,
        tx: &mut ClientSession,
        sandbox_id: &SandboxId,
        home: &SandboxHome,
        now_ms: i64,
    ) -> Result<(), WriterError> {
        settle_prepared_home(&PreparedStore(self), tx, sandbox_id.as_str(), home, now_ms).await
    }

    // formal: no decision — Translate the prepared allocation result to the existing store type.
    pub(super) async fn prepared_home_allocation_fence(
        &self,
        sandbox_id: &str,
    ) -> Result<HomeAllocationFence, WriterError> {
        Ok(
            match prepared_home_allocation_fence(&PreparedStore(self), sandbox_id).await? {
                PreparedAllocationFence::Open => HomeAllocationFence::Open,
                PreparedAllocationFence::Fenced => HomeAllocationFence::Fenced,
                PreparedAllocationFence::Missing => HomeAllocationFence::Missing,
            },
        )
    }
}

struct PreparedStore<'a>(&'a OutboxDebtStore);

#[async_trait::async_trait]
impl PreparedHomeReleasePort for PreparedStore<'_> {
    type Error = WriterError;
    type Home = SandboxHome;
    type Target = HomeTarget;
    type Transaction = ClientSession;
    type InsertOutcome = InsertOutcome;

    // formal: no decision — Observe the original released and native cleanup fields.
    fn released(&self, home: &SandboxHome) -> (bool, Option<bool>) {
        (
            home.released,
            home.native_pool.as_ref().map(|native| native.cleaned),
        )
    }

    // formal: no decision — Bind the original selected target without altering its evidence.
    fn target(&self, home: &SandboxHome) -> Option<HomeTarget> {
        bind_prepared_target(home)
    }

    // formal: no decision — Invoke the original pending debt writer with the same transaction.
    async fn upsert(
        &self,
        tx: &mut ClientSession,
        origin: PreparedHomeOrigin<'_>,
        target: HomeTarget,
        now_ms: i64,
    ) -> Result<InsertOutcome, WriterError> {
        let origin = bind_prepared_origin(origin);
        let intent = PendingIntent::HomeStorageRelease(Box::new(target));
        self.0
            .debts(tx)
            .put_pending(&origin, &intent, None, now_ms, None)
            .await
    }

    // formal: no decision — Encode the same immutable Home envelope, source marker and settlement evidence.
    fn prepare_settlement(
        &self,
        origin: PreparedHomeOrigin<'_>,
        target: HomeTarget,
        now_ms: i64,
    ) -> Result<PreparedSettlementWrite, WriterError> {
        let origin = bind_prepared_origin(origin);
        let intent = PendingIntent::HomeStorageRelease(Box::new(target));
        let PendingIntent::HomeStorageRelease(ref target) = intent else {
            return Err(WriterError::Invalid("prepared home intent"));
        };
        let (kind, payload) = intent.immutable_payload(&origin)?;
        let mut envelope = origin.envelope(kind)?;
        let key = string(&envelope, "_id")?.to_owned();
        envelope.insert("payload", payload);
        envelope.insert("source_guard", Bson::Null);
        let evidence_id = settlement_evidence(&key, target)?;
        let settlement = doc! {"at_ms": now_ms, "evidence_id": evidence_id};
        Ok(PreparedSettlementWrite {
            kind,
            key,
            envelope,
            settlement,
        })
    }

    // formal: no decision — Observe the original debt in the same transaction.
    async fn read_debt(
        &self,
        tx: &mut ClientSession,
        key: &str,
    ) -> Result<Option<Document>, WriterError> {
        self.0.read(tx, key).await
    }

    // formal: no decision — Write the original Pending-to-Settled update through the same session.
    async fn settle_pending(
        &self,
        tx: &mut ClientSession,
        write: PreparedSettlementWrite,
    ) -> Result<u64, WriterError> {
        let updated = self
            .0
            .rows
            .update_one(
                doc! {"_id": &write.key, "kind": write.kind.as_str(), "status": PENDING.as_str()},
                doc! {
                    "$set": {"status": SETTLED.as_str(), "settlement": write.settlement},
                    "$unset": {"claim": "", "last_error": ""},
                },
            )
            .session(tx)
            .await?;
        Ok(updated.matched_count)
    }

    // formal: no decision — Insert the original settled row with the same clock and session.
    async fn insert_settled(
        &self,
        tx: &mut ClientSession,
        write: PreparedSettlementWrite,
        now_ms: i64,
    ) -> Result<(), WriterError> {
        let mut envelope = write.envelope;
        envelope.extend(doc! {
            "status": SETTLED.as_str(),
            "created_at_ms": now_ms,
            "next_attempt_at_ms": now_ms,
            "pending_activated_at_ms": now_ms,
            "attempts": 1_i64,
            "settlement": write.settlement,
        });
        self.0.rows.insert_one(envelope).session(tx).await?;
        Ok(())
    }

    // formal: no decision — Observe adoption from the original Sandbox collection.
    async fn adopted(&self, sandbox: &str) -> Result<bool, WriterError> {
        Ok(self
            .0
            .sandboxes
            .find_one(doc! {"_id": sandbox})
            .projection(doc! {"_id": 1})
            .await?
            .is_some())
    }

    // formal: no decision — Read the original unowned reservation's state and preserve its parsing error.
    async fn reservation_state(&self, sandbox: &str) -> Result<Option<String>, WriterError> {
        let row = self
            .0
            .native_prepared
            .find_one(doc! {
                "_id": sandbox, "kind": "reservation", "record.ownership": Bson::Null,
            })
            .projection(doc! {"state": 1})
            .await?;
        row.as_ref()
            .map(|row| string(row, "state").map(str::to_owned))
            .transpose()
    }

    // formal: no decision — Return the original unreleased Home error.
    fn invalid_unreleased(&self) -> WriterError {
        WriterError::Invalid("unreleased prepared home")
    }

    // formal: no decision — Map the original stored status error.
    fn stored_field_error(&self, error: StoredFieldError) -> WriterError {
        super::fields::writer_error(error)
    }

    // formal: no decision — Return the original immutable-envelope conflict.
    fn duplicate(&self) -> WriterError {
        WriterError::DuplicateConflict
    }

    // formal: no decision — Return the original phase or CAS supersession.
    fn superseded(&self) -> WriterError {
        WriterError::Superseded
    }
}

#[cfg(test)]
#[path = "prepared_home_tests.rs"]
mod tests;
