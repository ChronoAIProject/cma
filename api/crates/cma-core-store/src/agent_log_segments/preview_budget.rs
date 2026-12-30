use super::{
    corrupt,
    read_observation::{ReadObservation, ReadPort},
    TransactionLogError,
};
use crate::agent_log_reader_rules::{
    permits_preview_read, preview_payload_capacity, preview_size_matches,
};
use crate::agent_log_storage::preview_source_row;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{
    bson::{self, doc, Document, RawDocumentBuf},
    ClientSession, Collection,
};
use std::{marker::PhantomData, time::Duration};
use tokio::time::Instant;

mod rules;

#[cfg(verus_keep_ghost)]
include!("preview_budget/exports_spec.rs");

tokio::task_local! {
    static CATALOG_BYTES: std::cell::Cell<(usize, usize)>;
}

// formal: blocked — Charge the BSON catalog row inside the current task-local cap. | Tokio task_local and MongoDB BSON | rules::catalog_charge checks exact saturated usage and refusal.
pub fn catalog_response(row: &Document) -> Result<(), &'static str> {
    CATALOG_BYTES
        .try_with(|counter| {
            let (used, limit) = counter.get();
            let size = bson::serialize_to_vec(row)
                .map_err(|_| "Query index inventory malformed")?
                .len();
            let (used, admitted) = rules::catalog_charge(used, limit, size);
            counter.set((used, limit));
            if !admitted {
                return Err("Preview index inventory exceeds source budget");
            }
            Ok(())
        })
        .unwrap_or(Ok(()))
}

pub const MAX_SOURCE_BYTES: usize = 8 * 1024 * 1024;
pub const READ_DEADLINE: Duration = Duration::from_secs(2);

pub struct PreviewBudget<P> {
    port: PhantomData<P>,
    remaining: usize,
    deadline: Instant,
    pub reads: usize,
    pub bytes: usize,
}

pub struct PreviewRows {
    source: Collection<Document>,
    filter: Document,
    after: Option<i64>,
    remaining: usize,
}

impl PreviewRows {
    // formal: no decision — Retain the source, filter and initial scan limit.
    pub fn new(source: Collection<Document>, filter: Document, limit: usize) -> Self {
        Self {
            source,
            filter,
            after: None,
            remaining: limit,
        }
    }

    // formal: blocked — Select the exact cursor query and charge one allowance after a successful read. | MongoDB BSON and driver | rules::scan_plan and rules::remaining_rows check query and scan progression.
    pub async fn next<P: ReadPort>(
        &mut self,
        session: &mut ClientSession,
        budget: &mut PreviewBudget<P>,
    ) -> Result<Option<RawDocumentBuf>, TransactionLogError> {
        let (filter, (sort_field, direction)) = match rules::scan_plan(self.remaining, self.after) {
            rules::ScanPlan::Complete => return Ok(None),
            rules::ScanPlan::First { sort } => (self.filter.clone(), sort),
            rules::ScanPlan::StrictlyAfter {
                field,
                operator,
                cursor,
                sort,
            } => (
                doc! {"$and":[self.filter.clone(), {field:{operator:cursor}}]},
                sort,
            ),
        };
        let row = budget
            .raw(
                &self.source,
                filter,
                Some(doc! {sort_field: direction}),
                session,
            )
            .await?;
        self.remaining = rules::remaining_rows(self.remaining, row.is_some());
        if let Some(row) = &row {
            self.after = Some(row.get_i64("seq").map_err(|_| corrupt())?);
        }
        Ok(row)
    }
}

impl<P: ReadPort> PreviewBudget<P> {
    // formal: blocked — Initialize one deadline from the current clock and fixed preview duration. | Tokio Instant | permits_preview_read checks admission against the observed expiry.
    pub fn new() -> Self {
        Self {
            port: PhantomData,
            remaining: MAX_SOURCE_BYTES,
            deadline: Instant::now() + READ_DEADLINE,
            reads: 0,
            bytes: 0,
        }
    }

    // formal: blocked — Check expiry at or after the original deadline before permitting a read. | Tokio Instant | permits_preview_read checks the observed expiry and remaining envelope allowance.
    pub fn check(&self) -> Result<(), TransactionLogError> {
        if !permits_preview_read(Instant::now() >= self.deadline, self.remaining) {
            return Err(SandboxStoreError::AgentLogCapacityExceeded.into());
        }
        Ok(())
    }

    // formal: blocked — Check the live preview before admitting the signed payload size. | Tokio Instant | rules::permits_payload binds the signed size to the remaining capacity after the reserved envelope.
    pub fn require_bytes(&self, bytes: i64) -> Result<(), TransactionLogError> {
        self.check()?;
        if !rules::permits_payload(self.remaining, bytes) {
            return Err(SandboxStoreError::AgentLogCapacityExceeded.into());
        }
        Ok(())
    }

    // formal: blocked — Record the read and its bytes before checking residual capacity and deadline. | Tokio Instant | rules::source_charge checks the charge and remaining bytes.
    pub fn charge(&mut self, bytes: usize) -> Result<(), TransactionLogError> {
        let (reads, charged, remaining) =
            rules::source_charge(self.reads, self.bytes, self.remaining, bytes);
        // Preserve Rust's original overflow behavior for the public counter.
        self.reads = reads.unwrap_or_else(|| self.reads + 1);
        self.bytes = charged;
        self.remaining = remaining.ok_or(SandboxStoreError::AgentLogCapacityExceeded)?;
        self.check()
    }

    // formal: blocked — Encode the BSON size marker and padded payload bound after live admission. | MongoDB BSON | permits_preview_read and preview_payload_capacity check capacity before projection.
    pub fn projection(&self) -> Result<Document, TransactionLogError> {
        self.check()?;
        let limit =
            i64::try_from(preview_payload_capacity(self.remaining)).map_err(|_| corrupt())?;
        Ok(
            doc! {"_id":0,"preview_size":{"$bsonSize":"$$ROOT"},"preview_row":{"$cond":[{"$lte":[{"$bsonSize":"$$ROOT"},limit]},"$$ROOT",null]}},
        )
    }

    // formal: blocked — Charge the raw envelope before validating the decoded signed size and BSON row. | MongoDB BSON | rules::raw_read_charge, rules::source_charge and preview_size_matches check byte accounting and exact marker identity.
    pub fn unpack(&mut self, raw: RawDocumentBuf) -> Result<RawDocumentBuf, TransactionLogError> {
        self.charge(rules::raw_read_charge(Some(raw.as_bytes().len())))?;
        let size = raw
            .get_i32("preview_size")
            .map(i64::from)
            .or_else(|_| raw.get_i64("preview_size"))
            .map_err(|_| corrupt())?;
        let row = raw
            .get_document("preview_row")
            .map_err(|_| SandboxStoreError::AgentLogCapacityExceeded)?
            .to_owned();
        if !preview_size_matches(size, row.as_bytes().len() as i64) {
            return Err(corrupt().into());
        }
        Ok(row)
    }

    // formal: blocked — Use the caller ordering and zero offset for a preview read. | MongoDB driver | rules::query_plan checks QueryKind::CurrentOrder.
    pub async fn raw(
        &mut self,
        source: &Collection<Document>,
        filter: Document,
        sort: Option<Document>,
        session: &mut ClientSession,
    ) -> Result<Option<RawDocumentBuf>, TransactionLogError> {
        self.planned_read(
            source,
            filter,
            sort,
            rules::QueryKind::CurrentOrder,
            session,
        )
        .await
    }

    // formal: blocked — Use the exact requested offset with caller ordering. | MongoDB driver | rules::query_plan checks QueryKind::CallerOffset.
    pub async fn raw_at_offset(
        &mut self,
        source: &Collection<Document>,
        filter: Document,
        sort: Option<Document>,
        offset: u64,
        session: &mut ClientSession,
    ) -> Result<Option<RawDocumentBuf>, TransactionLogError> {
        self.planned_read(
            source,
            filter,
            sort,
            rules::QueryKind::CallerOffset(offset),
            session,
        )
        .await
    }

    // formal: blocked — Read preceding sequence using the original index and zero offset. | MongoDB driver | rules::query_plan checks QueryKind::PreviousSequence.
    pub async fn preceding_log_row(
        &mut self,
        source: &Collection<Document>,
        filter: Document,
        session: &mut ClientSession,
    ) -> Result<Option<RawDocumentBuf>, TransactionLogError> {
        self.planned_read(
            source,
            filter,
            None,
            rules::QueryKind::PreviousSequence,
            session,
        )
        .await
    }

    // formal: blocked — Encode the checked query controls before issuing the driver call. | MongoDB BSON | rules::query_plan checks the actual form, offset, sort and index name.
    async fn planned_read(
        &mut self,
        source: &Collection<Document>,
        filter: Document,
        sort: Option<Document>,
        kind: rules::QueryKind,
        session: &mut ClientSession,
    ) -> Result<Option<RawDocumentBuf>, TransactionLogError> {
        let plan = rules::query_plan(&kind);
        let sort = plan
            .sort_override
            .map_or(sort, |(field, direction)| Some(doc! {field: direction}));
        let hint = plan
            .hint_name
            .map(|name| mongodb::options::Hint::Name(name.into()));
        self.find_raw(source, filter, sort, plan.offset, hint, session)
            .await
    }

    // formal: blocked — Apply the original projection, session and unchanged deadline before charging the result. | MongoDB driver and Tokio timeout_at | preview_payload_capacity, rules::raw_read_charge and rules::source_charge check projection and charges.
    async fn find_raw(
        &mut self,
        source: &Collection<Document>,
        filter: Document,
        sort: Option<Document>,
        offset: u64,
        hint: Option<mongodb::options::Hint>,
        session: &mut ClientSession,
    ) -> Result<Option<RawDocumentBuf>, TransactionLogError> {
        let source = source.clone_with_type::<RawDocumentBuf>();
        let mut read = P::find(source.name());
        let find = preview_source_row(&source, filter, self.projection()?, sort, offset, hint);
        let raw = tokio::time::timeout_at(self.deadline, find.session(session))
            .await
            .map_err(|_| SandboxStoreError::AgentLogCapacityExceeded)?
            .map_err(TransactionLogError::Driver)?;
        let result = match raw {
            Some(raw) => {
                read.document(raw.as_bytes().len());
                Some(self.unpack(raw)?)
            }
            None => {
                self.charge(rules::raw_read_charge(None))?;
                None
            }
        };
        read.complete();
        Ok(result)
    }

    // formal: blocked — Decode BSON only after the checked read and charge succeed. | MongoDB BSON and driver | rules::source_charge checks the prior envelope charge.
    pub async fn document(
        &mut self,
        source: &Collection<Document>,
        filter: Document,
        sort: Option<Document>,
        session: &mut ClientSession,
    ) -> Result<Option<Document>, TransactionLogError> {
        self.raw(source, filter, sort, session)
            .await?
            .map(|raw| Document::try_from(raw).map_err(|_| corrupt().into()))
            .transpose()
    }

    // formal: blocked — Charge the exact encoded document length or propagate the serialization refusal. | MongoDB BSON | rules::source_charge checks raw byte accounting.
    pub fn charge_document(&mut self, row: &Document) -> Result<(), TransactionLogError> {
        self.charge(bson::serialize_to_vec(row).map_err(|_| corrupt())?.len())
    }

    // formal: blocked — Run the catalog inspection under its task-local cap before charging the observed bytes. | Tokio task_local and async Future | rules::catalog_charge and rules::source_charge check both charges.
    pub async fn catalog<F: std::future::Future>(
        &mut self,
        read: F,
    ) -> Result<F::Output, TransactionLogError> {
        self.check()?;
        let (result, bytes) = CATALOG_BYTES
            .scope(std::cell::Cell::new((0, self.remaining)), async {
                let result = read.await;
                (result, CATALOG_BYTES.with(|counter| counter.get().0))
            })
            .await;
        self.charge(bytes)?;
        Ok(result)
    }
}
