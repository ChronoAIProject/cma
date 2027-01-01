use super::*;
use cma_core_store::create_rollback::home_dispatch::{
    single_home_dispatch, HOME_DISPATCH, HOME_SINGLE_SEND_ORIGIN,
};
use cma_core_store::outbox_debt_transaction::{self as debt_rows, DebtSession, OriginRows};
use cma_sandbox_ops::outbox_custody_rules::custody_write_matched;
use cma_sandbox_ops::outbox_debt_write_rules::{dispatch_time_left, mint_dispatch, MintDispatch};
use cma_sandbox_ops::outbox_pending_authorization_rules as pending_rules;
use cma_sandbox_ops::outbox_records::debt_transaction::{
    require_lease, DebtChecks, DebtTransaction,
};
use cma_sandbox_ops::outbox_records::pending_authorization::HomeDispatchMarks;
use cma_sandbox_ops::outbox_records::settlement as proof;

#[cfg(test)]
#[path = "writer/pending_auth_tests.rs"]
mod pending_auth;

const HOME_MARKS: HomeDispatchMarks = HomeDispatchMarks {
    dispatch: HOME_DISPATCH,
    single_origin: HOME_SINGLE_SEND_ORIGIN,
    single_send: single_home_dispatch,
};

pub(super) const CHECKS: DebtChecks = DebtChecks {
    rows: super::ROW_CHECKS,
    home: HOME_MARKS,
};

// formal: blocked — Convert the existing guarded Mongo driver error and preserve its original payload or the invalid fence reason. | store::outbox_debts::claim_metadata::guarded_write_error_preserves_driver_payload
pub(super) fn guarded_write_error(error: GuardedWriteError) -> WriterError {
    WriterError::from(error)
}

impl OutboxDebtStore {
    // formal: no decision — Lend the existing collections and the original session.
    pub(super) fn debts<'a>(&'a self, session: &'a mut ClientSession) -> DebtTransaction<'a> {
        DebtTransaction {
            debts: DebtSession::new(&self.rows, session),
            origins: OriginRows {
                sandboxes: &self.sandboxes,
                workspaces: &self.workspaces,
                agents: &self.agents,
            },
            checks: CHECKS,
        }
    }

    // formal: no decision — Read a single debt in the original transaction.
    pub(super) async fn read(
        &self,
        tx: &mut ClientSession,
        key: &str,
    ) -> Result<Option<Document>, WriterError> {
        Ok(debt_rows::read_row(&self.rows, key, tx).await?)
    }

    // formal: no decision — Read the original guard on the same session.
    pub(in crate::store) async fn read_guard(
        &self,
        tx: &mut ClientSession,
        guard: &GuardRef,
    ) -> Result<Document, WriterError> {
        self.debts(tx).read_guard(guard).await
    }

    // formal: blocked — Write an open guard once, from exactly the identity that was read, through outbox_custody_rules::custody_write_matched. | MongoDB driver | The driver call and its session are outside the proof. | outbox::debt_store_mongo_tests::outbox_writer_guard_activation_and_clear_are_fenced
    async fn update_guard(
        &self,
        tx: &mut ClientSession,
        guard: &GuardRef,
        row: &Document,
        update: impl Into<mongodb::options::UpdateModifications>,
    ) -> Result<(), WriterError> {
        let filter = debt_rows::open_guard_filter(guard.envelope()?, row);
        let matched = debt_rows::write_debt(&self.rows, filter, update, tx).await?;
        if !custody_write_matched(matched) {
            return Err(WriterError::Superseded);
        }
        Ok(())
    }
}

// formal: blocked — Keep each answer of the guarded Sandbox write under its own writer error. | cma_core_store::guarded::TransitionOutcome | The type of the other crate has no proved form. | store::outbox_debts::writer::tests::only_an_applied_sandbox_write_reserves
fn reserved_on_sandbox(change: TransitionOutcome) -> Result<(), WriterError> {
    match change {
        TransitionOutcome::Applied => Ok(()),
        TransitionOutcome::StaleFence => Err(WriterError::StaleFence),
        TransitionOutcome::Superseded => Err(WriterError::Superseded),
    }
}

const CREATE_KINDS: &[&str] = &pending_rules::CREATE_KINDS;
impl DebtWriter for OutboxDebtStore {
    // formal: no decision — Lend the caller's session to the debt writer in Sandbox Ops.
    async fn put_guard(
        &self,
        tx: &mut ClientSession,
        origin: &Origin,
        mint_key: &DerivedOpKey,
        now_ms: i64,
    ) -> Result<GuardRef, WriterError> {
        self.debts(tx).put_guard(origin, mint_key, now_ms).await
    }

    // formal: blocked — Reserve the single dispatch on the Sandbox and then on the guard, both on the same session, through outbox_debt_write_rules::mint_dispatch. | MongoDB driver | The driver call and its session are outside the proof. | outbox::debt_store_mongo_tests::outbox_writer_guard_activation_and_clear_are_fenced
    async fn record_mint_dispatch_intent(
        &self,
        tx: &mut ClientSession,
        guard: &GuardRef,
        prepared: &PreparedMintIdentity,
    ) -> Result<DispatchReservation, WriterError> {
        let origin = &guard.origin;
        let parent = self.debts(tx).origin_row(origin).await?;
        require_lease(&parent, &["provisioning"], CREATE_KINDS, "executing")?;
        prepared.validate()?;
        let row = self.read_guard(tx, guard).await?;
        let encoded = encode(prepared)?;
        let recorded = optional_document(&row, "prepared")?.map(|stored| *stored == encoded);
        match mint_dispatch(status(&row)?, recorded) {
            MintDispatch::Reserve => {}
            MintDispatch::Existing => return Ok(DispatchReservation::Existing),
            MintDispatch::Conflict => return Err(WriterError::DuplicateConflict),
            MintDispatch::Superseded => return Err(WriterError::Superseded),
        }
        // A single-use dispatch cannot be retried on takeover. Leave half a
        // grant for the POST and durable response, measured on the server.
        let lease = layer2_core::sandbox::lifecycle::ActiveOpLease::LEASE_DURATION;
        let remaining = dispatch_time_left(lease.as_millis() as i64);
        let change = cma_core_store::outbox_mint_dispatch::reserve_mint_dispatch(
            &self.sandboxes,
            origin.sandbox_id.as_str(),
            origin.write_fence,
            remaining,
            &guard.debt_key,
            tx,
        )
        .await
        .map_err(guarded_write_error)?;
        reserved_on_sandbox(change)?;
        let issuing_member = parent
            .get_document("op_lease")
            .and_then(|lease| lease.get_str("owner_member"))
            .map_err(|_| WriterError::Invalid("mint guard missing op_lease.owner_member"))?;
        nonempty(issuing_member)?;
        let fence = signed(origin.write_fence)?;
        let dispatch = debt_rows::mint_dispatch_update(encoded, issuing_member, fence);
        self.update_guard(tx, guard, &row, dispatch).await?;
        Ok(DispatchReservation::Reserved)
    }

    // formal: no decision — Lend the caller's session to the debt writer in Sandbox Ops.
    async fn settle_guard(
        &self,
        tx: &mut ClientSession,
        guard: &GuardRef,
        completion: &Op1SuccessAuthority,
    ) -> Result<GuardOutcome, WriterError> {
        self.debts(tx)
            .settle_guard(guard, completion.prepared())
            .await
    }

    // formal: no decision — Lend the caller's session to the debt writer in Sandbox Ops.
    async fn activate_guard(
        &self,
        tx: &mut ClientSession,
        guard: &GuardRef,
        _rollback: &Op1RollbackAuthority,
        now_ms: i64,
    ) -> Result<GuardOutcome, WriterError> {
        self.debts(tx).activate_guard(guard, now_ms).await
    }

    // formal: no decision — Lend the caller's session to the debt writer in Sandbox Ops.
    async fn upsert_pending(
        &self,
        tx: &mut ClientSession,
        origin: &Origin,
        intents: &[PendingIntent],
        now_ms: i64,
    ) -> Result<Vec<InsertOutcome>, WriterError> {
        self.debts(tx).upsert_pending(origin, intents, now_ms).await
    }

    // formal: no decision — Forward the transfer without prefetched rows.
    async fn transfer_mint_guard(
        &self,
        tx: &mut ClientSession,
        original_guard: &GuardRef,
        winning_origin: &Origin,
        targets: &[CredentialTarget],
        now_ms: i64,
    ) -> Result<RetireCredentialGroup, WriterError> {
        self.transfer_mint_guard_for_retirement(
            tx,
            original_guard,
            winning_origin,
            targets,
            now_ms,
            RetireDebtContext::default(),
            None::<fn(Vec<CredentialTarget>) -> SealedCredentialAuthority>,
        )
        .await
    }

    // formal: no decision — Lend the caller's session to the debt writer in Sandbox Ops.
    async fn settled_for_fence(
        &self,
        tx: &mut ClientSession,
        retire_origin: &Origin,
        expected: &ExpectedDebtGroups,
    ) -> Result<SettlementGate, WriterError> {
        self.debts(tx)
            .settled_for_fence(retire_origin, expected)
            .await
    }

    // formal: no decision — Forward the owner gate on the same session.
    async fn settled_for_owner(
        &self,
        tx: &mut ClientSession,
        owner: &SubjectId,
    ) -> Result<SettlementGate, WriterError> {
        let debts = &mut DebtSession::new(&self.rows, tx);
        proof::check_owner(debts, owner, super::ROW_CHECKS).await
    }

    // formal: no decision — Forward the released slots on the same session.
    async fn offset_quota_release(
        &self,
        tx: &mut ClientSession,
        owner: &SubjectId,
    ) -> Result<u64, WriterError> {
        self.acknowledge_released_slots(tx, owner).await
    }
}

#[cfg(test)]
#[path = "writer_tests.rs"]
mod tests;
