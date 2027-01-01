//! Storage steps of a cleanup debt inside the transaction that owns it.
//!
//! Every step takes the collection and the caller's original session. No step
//! opens, commits or repeats a transaction. A step returns the stored row or
//! the number of rows its exact filter matched. The debt's owner decides.

use cma_types::OutboxStatus;
use mongodb::{
    bson::{doc, Bson, Document},
    options::UpdateModifications,
    ClientSession, Collection, SessionCursor,
};

use cma_sandbox_domain::outbox_debt::DebtResource;
use crate::outbox_debt_storage::{read_credential_seal_row, write_credential_seal, WriterError};

pub mod rules;
use rules::first_activation;

/// Read one origin or debt row by its identifier.
// formal: blocked — Read one row by its identifier on the caller's session. | MongoDB driver | The driver call and its session are outside the proof. | outbox_debt_transaction::guard_steps_stay_in_the_original_session
pub async fn read_row(
    rows: &Collection<Document>,
    id: &str,
    session: &mut ClientSession,
) -> Result<Option<Document>, WriterError> {
    Ok(rows.find_one(doc! {"_id": id}).session(session).await?)
}

/// Read the owner's Sandbox unless its retirement has begun.
// formal: blocked — Read the exact owner's Sandbox outside retirement on the caller's session. | MongoDB driver | The BSON filter and the driver call are outside the proof. | outbox_debt_transaction::an_open_sandbox_is_the_owners_and_not_retiring
pub async fn read_open_sandbox(
    sandboxes: &Collection<Document>,
    sandbox_id: &str,
    owner_id: &str,
    session: &mut ClientSession,
) -> Result<Option<Document>, WriterError> {
    Ok(sandboxes
        .find_one(open_sandbox_filter(sandbox_id, owner_id))
        .session(session)
        .await?)
}

// formal: blocked — Encode the exact identifier and owner and exclude both retirement states. | BSON boundary | The MongoDB filter document is outside the proof. | outbox_debt_transaction::debt_filters_keep_their_stored_form
pub fn open_sandbox_filter(sandbox_id: &str, owner_id: &str) -> Document {
    doc! {
        "_id": sandbox_id, "owner": owner_id,
        "status": {"$nin": ["retiring", "retired"]},
    }
}

/// Complete a new debt row: the optional extra field, then the initial status,
/// the times and the attempt counter. Only a pending row records its activation.
// formal: core — Append the extra field and the initial state to the immutable envelope in the stored order. | BSON boundary | The BSON document is outside the proof. | outbox_debt_transaction::rules::first_activation
pub fn new_debt_row(
    mut envelope: Document,
    extra: Option<(&str, Document)>,
    status: OutboxStatus,
    now_ms: i64,
) -> Document {
    if let Some((field, value)) = extra {
        envelope.insert(field, value);
    }
    envelope.extend(doc! {
        "status": status.as_str(), "created_at_ms": now_ms,
        "next_attempt_at_ms": now_ms, "attempts": 0_i64,
    });
    if let Some(activated_at_ms) = first_activation(status, now_ms) {
        envelope.insert("pending_activated_at_ms", activated_at_ms);
    }
    envelope
}

/// Insert one debt row. A concurrent insert may abort the transaction, and the
/// caller then receives MongoDB's original error.
// formal: blocked — Insert one row on the caller's session and keep the driver's error. | MongoDB driver | The driver call and its session are outside the proof. | outbox_debt_transaction::guard_steps_stay_in_the_original_session
pub async fn insert_debt(
    rows: &Collection<Document>,
    row: Document,
    session: &mut ClientSession,
) -> Result<(), WriterError> {
    rows.insert_one(row).session(session).await?;
    Ok(())
}

/// The guard is still open and its prepared request is the one just read.
// formal: blocked — Encode the guard's envelope, its open state and the exact prepared request that was read. | BSON boundary | The MongoDB filter document is outside the proof. | outbox_debt_transaction::debt_filters_keep_their_stored_form
pub fn open_guard_filter(guard: Document, stored: &Document) -> Document {
    let mut filter = guard;
    let missing = || Bson::Document(doc! {"$exists": false});
    filter.extend(doc! {
        "status": OutboxStatus::GuardPending.as_str(),
        "guard_resolution": {"$exists": false},
        "prepared": stored.get("prepared").cloned().unwrap_or_else(missing),
    });
    filter
}

/// Record how the guard ended. A due time also starts its cleanup.
// formal: blocked — Encode the final status, the resolution and the optional due time. | BSON boundary | The MongoDB update document is outside the proof. | outbox_debt_transaction::guard_updates_keep_their_stored_form
pub fn guard_resolution_update(
    status: OutboxStatus,
    resolution: Document,
    due_at_ms: Option<i64>,
) -> Document {
    let mut set = doc! {"status": status.as_str(), "guard_resolution": resolution};
    if let Some(due_at_ms) = due_at_ms {
        set.insert("next_attempt_at_ms", due_at_ms);
        set.insert("pending_activated_at_ms", due_at_ms);
    }
    doc! {"$set": set}
}

/// Record the dispatched credential request with the server's clock.
// formal: blocked — Encode the exact prepared request, its issuer and the server time. | BSON boundary | The MongoDB update pipeline is outside the proof. | outbox_debt_transaction::guard_updates_keep_their_stored_form
pub fn mint_dispatch_update(
    prepared: Document,
    issuing_member: &str,
    issuing_fence: i64,
) -> Vec<Document> {
    vec![doc! {"$set": {
        "prepared": {"$literal": prepared},
        "mint_issuing_member": issuing_member,
        "mint_issuing_fence": issuing_fence,
        "mint_dispatched_at_ms": {"$toLong": "$$NOW"},
    }}]
}

/// The lease still has the given time left by the server's clock.
// formal: blocked — Compare the lease end with the server time plus the remaining time. | BSON boundary | The MongoDB expression is outside the proof. | outbox_debt_transaction::debt_filters_keep_their_stored_form
pub fn remaining_lease_filter(remaining_ms: i64) -> Document {
    doc! {"$expr": {"$gt": [
        "$op_lease.lease_until_ms",
        {"$add": [{"$toLong": "$$NOW"}, remaining_ms]},
    ]}}
}

/// The guard ended with this resolution and has no successor yet.
// formal: blocked — Encode the guard's envelope, its settled resolution and the absent successor. | BSON boundary | The MongoDB filter document is outside the proof. | outbox_debt_transaction::debt_filters_keep_their_stored_form
pub fn unlinked_guard_filter(guard: Document, resolution: Document) -> Document {
    let mut filter = guard;
    filter.extend(doc! {
        "status": OutboxStatus::Settled.as_str(),
        "guard_resolution": resolution,
        "retirement_successor": {"$exists": false},
    });
    filter
}

// formal: blocked — Encode the exact successor of a settled guard. | BSON boundary | The MongoDB update document is outside the proof. | outbox_debt_transaction::guard_updates_keep_their_stored_form
pub fn guard_successor_update(successor: Document) -> Document {
    doc! {"$set": {"retirement_successor": successor}}
}

/// Apply one guarded write and return how many rows its exact filter matched.
// formal: blocked — Apply the supplied guarded write on the caller's session and return the matched count. | MongoDB driver | The driver call and its session are outside the proof. | outbox_debt_transaction::guard_steps_stay_in_the_original_session
pub async fn write_debt(
    rows: &Collection<Document>,
    filter: Document,
    update: impl Into<UpdateModifications>,
    session: &mut ClientSession,
) -> Result<u64, WriterError> {
    let changed = rows.update_one(filter, update).session(session).await?;
    Ok(changed.matched_count)
}

/// Every debt row of one owner, read in the caller's transaction.
// formal: blocked — Open the owner's debt rows on the caller's session. | MongoDB driver | The driver cursor and its session are outside the proof. | outbox_debt_transaction::guard_steps_stay_in_the_original_session
pub async fn owner_debts(
    rows: &Collection<Document>,
    owner_id: &str,
    session: &mut ClientSession,
) -> Result<SessionCursor<Document>, WriterError> {
    Ok(rows
        .find(doc! {"owner_id": owner_id})
        .session(session)
        .await?)
}

/// The debt rows together with the caller's original session. Every read and write of a debt stays
/// in the caller's transaction. Nothing here opens, commits or repeats one.
pub struct DebtSession<'a> {
    debts: &'a Collection<Document>,
    session: &'a mut ClientSession,
}

impl<'a> DebtSession<'a> {
    // formal: no decision — Keep the rows and the session of the caller.
    pub fn new(debts: &'a Collection<Document>, session: &'a mut ClientSession) -> Self {
        Self { debts, session }
    }

    // formal: no decision — Forward the identifier to the same session.
    pub async fn read(&mut self, key: &str) -> Result<Option<Document>, WriterError> {
        read_row(self.debts, key, self.session).await
    }

    /// Every debt of one owner. Between two rows, other debts may be read in the same session.
    // formal: no decision — Forward the owner to the same session.
    pub async fn owner_debts(&mut self, owner_id: &str) -> Result<OwnerDebts, WriterError> {
        owner_debts(self.debts, owner_id, self.session)
            .await
            .map(OwnerDebts)
    }
}

/// The open list of one owner's debts.
pub struct OwnerDebts(SessionCursor<Document>);

impl OwnerDebts {
    // formal: blocked — Read the next row on the session that opened the list. | MongoDB driver | The driver cursor and its session are outside the proof. | outbox_debt_transaction::a_debt_session_stays_in_the_callers_transaction
    pub async fn next(
        &mut self,
        debts: &mut DebtSession<'_>,
    ) -> Result<Option<Document>, WriterError> {
        Ok(self.0.next(debts.session).await.transpose()?)
    }
}

/// The collections that hold the origins of debts.
#[derive(Clone, Copy)]
pub struct OriginRows<'a> {
    pub sandboxes: &'a Collection<Document>,
    pub workspaces: &'a Collection<Document>,
    pub agents: &'a Collection<Document>,
}

/// The steps that bind a debt to its origin and write it, all in the caller's transaction.
impl DebtSession<'_> {
    // formal: no decision — Read the resource from the collection of its kind on the same session.
    pub async fn read_origin(
        &mut self,
        origins: OriginRows<'_>,
        resource: &DebtResource,
    ) -> Result<Option<Document>, WriterError> {
        let (rows, id) = match resource {
            DebtResource::Sandbox(id) => (origins.sandboxes, id.as_str()),
            DebtResource::Workspace(id) => (origins.workspaces, id.as_str()),
            DebtResource::Agent(id) => (origins.agents, id.as_str()),
        };
        read_row(rows, id, self.session).await
    }

    // formal: no decision — Forward the Sandbox and its owner to the same session.
    pub async fn read_open_sandbox(
        &mut self,
        origins: OriginRows<'_>,
        sandbox_id: &str,
        owner_id: &str,
    ) -> Result<Option<Document>, WriterError> {
        read_open_sandbox(origins.sandboxes, sandbox_id, owner_id, self.session).await
    }

    // formal: no decision — Forward the new row to the same session.
    pub async fn insert(&mut self, row: Document) -> Result<(), WriterError> {
        insert_debt(self.debts, row, self.session).await
    }

    /// Insert new rows in their order with one command.
    // formal: blocked — Insert all rows in order on the caller's session and keep the driver's error. | MongoDB driver | The driver call and its session are outside the proof. | outbox_debt_transaction::a_debt_session_writes_in_the_callers_transaction
    pub async fn insert_all(&mut self, rows: Vec<Document>) -> Result<(), WriterError> {
        let insert = self.debts.insert_many(rows).ordered(true);
        insert.session(&mut *self.session).await?;
        Ok(())
    }

    /// Write a guard that is still open with exactly the request that was read.
    // formal: no decision — Forward the exact open guard and its update to the same session.
    pub async fn write_open_guard(
        &mut self,
        guard: Document,
        stored: &Document,
        update: Document,
    ) -> Result<u64, WriterError> {
        let filter = open_guard_filter(guard, stored);
        write_debt(self.debts, filter, update, self.session).await
    }

    /// Record the successor of a guard that ended with this resolution.
    // formal: no decision — Forward the exact guard without a successor to the same session.
    pub async fn link_successor(
        &mut self,
        guard: Document,
        resolution: Document,
        successor: Document,
    ) -> Result<u64, WriterError> {
        let filter = unlinked_guard_filter(guard, resolution);
        let update = guard_successor_update(successor);
        write_debt(self.debts, filter, update, self.session).await
    }

    // formal: no decision — Forward the exact identity to the same session.
    pub async fn read_seal_row(
        &mut self,
        identity: Document,
    ) -> Result<Option<Document>, WriterError> {
        read_credential_seal_row(self.debts, identity, self.session).await
    }

    // formal: no decision — Forward the exact identity and its authority to the same session.
    pub async fn write_seal(
        &mut self,
        identity: Document,
        authority: Document,
    ) -> Result<u64, WriterError> {
        write_credential_seal(self.debts, identity, authority, self.session).await
    }
}
