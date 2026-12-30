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

tokio::task_local! {
    static CATALOG_BYTES: std::cell::Cell<(usize, usize)>;
}

// formal: open — Enforce the encoded catalog byte cap without resetting the accumulated usage.
pub fn catalog_response(row: &Document) -> Result<(), &'static str> {
    CATALOG_BYTES
        .try_with(|counter| {
            let (used, limit) = counter.get();
            let size = bson::serialize_to_vec(row)
                .map_err(|_| "Query index inventory malformed")?
                .len();
            let used = used.saturating_add(size);
            counter.set((used, limit));
            if used > limit {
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

    // formal: open — Read the strict successor and maintain the requested preview row limit.
    pub async fn next<P: ReadPort>(
        &mut self,
        session: &mut ClientSession,
        budget: &mut PreviewBudget<P>,
    ) -> Result<Option<RawDocumentBuf>, TransactionLogError> {
        if self.remaining == 0 {
            return Ok(None);
        }
        let filter = self.after.map_or_else(
            || self.filter.clone(),
            |after| doc! {"$and":[self.filter.clone(), {"seq":{"$gt":after}}]},
        );
        let row = budget
            .raw(&self.source, filter, Some(doc! {"seq":1}), session)
            .await?;
        self.remaining -= 1;
        if let Some(row) = &row {
            self.after = Some(row.get_i64("seq").map_err(|_| corrupt())?);
        } else {
            self.remaining = 0;
        }
        Ok(row)
    }
}

impl<P: ReadPort> PreviewBudget<P> {
    // formal: open — Bind the initialized deadline to the fixed preview duration.
    pub fn new() -> Self {
        Self {
            port: PhantomData,
            remaining: MAX_SOURCE_BYTES,
            deadline: Instant::now() + READ_DEADLINE,
            reads: 0,
            bytes: 0,
        }
    }

    // formal: open — Bind the exact deadline comparison and remaining bytes to permits_preview_read.
    pub fn check(&self) -> Result<(), TransactionLogError> {
        if !permits_preview_read(Instant::now() >= self.deadline, self.remaining) {
            return Err(SandboxStoreError::AgentLogCapacityExceeded.into());
        }
        Ok(())
    }

    // formal: open — Check signed size conversion and payload capacity.
    pub fn require_bytes(&self, bytes: i64) -> Result<(), TransactionLogError> {
        self.check()?;
        if usize::try_from(bytes)
            .ok()
            .is_none_or(|bytes| bytes > preview_payload_capacity(self.remaining))
        {
            return Err(SandboxStoreError::AgentLogCapacityExceeded.into());
        }
        Ok(())
    }

    // formal: open — Preserve the read count, saturating byte accounting and remaining capacity.
    pub fn charge(&mut self, bytes: usize) -> Result<(), TransactionLogError> {
        self.reads += 1;
        self.bytes = self.bytes.saturating_add(bytes);
        self.remaining = self
            .remaining
            .checked_sub(bytes)
            .ok_or(SandboxStoreError::AgentLogCapacityExceeded)?;
        self.check()
    }

    // formal: open — Encode the bounded BSON projection and reject an exhausted budget.
    pub fn projection(&self) -> Result<Document, TransactionLogError> {
        self.check()?;
        let limit =
            i64::try_from(preview_payload_capacity(self.remaining)).map_err(|_| corrupt())?;
        Ok(
            doc! {"_id":0,"preview_size":{"$bsonSize":"$$ROOT"},"preview_row":{"$cond":[{"$lte":[{"$bsonSize":"$$ROOT"},limit]},"$$ROOT",null]}},
        )
    }

    // formal: open — Charge the raw envelope and validate the precise signed BSON size.
    pub fn unpack(&mut self, raw: RawDocumentBuf) -> Result<RawDocumentBuf, TransactionLogError> {
        self.charge(raw.as_bytes().len())?;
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

    // formal: open — Preserve the zero offset and the caller’s sort and session.
    pub async fn raw(
        &mut self,
        source: &Collection<Document>,
        filter: Document,
        sort: Option<Document>,
        session: &mut ClientSession,
    ) -> Result<Option<RawDocumentBuf>, TransactionLogError> {
        self.raw_at_offset(source, filter, sort, 0, session).await
    }

    // formal: open — Use the precise caller offset without an index hint.
    pub async fn raw_at_offset(
        &mut self,
        source: &Collection<Document>,
        filter: Document,
        sort: Option<Document>,
        offset: u64,
        session: &mut ClientSession,
    ) -> Result<Option<RawDocumentBuf>, TransactionLogError> {
        self.find_raw(source, filter, sort, offset, None, session)
            .await
    }

    // formal: open — Use the original descending sequence order and exact index hint.
    pub async fn preceding_log_row(
        &mut self,
        source: &Collection<Document>,
        filter: Document,
        session: &mut ClientSession,
    ) -> Result<Option<RawDocumentBuf>, TransactionLogError> {
        self.find_raw(
            source,
            filter,
            Some(doc! {"seq": -1}),
            0,
            Some(mongodb::options::Hint::Name("agent_log_sequence".into())),
            session,
        )
        .await
    }

    // formal: open — Bind the MongoDB deadline, exact padded projection and raw result accounting.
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
                self.charge(5)?;
                None
            }
        };
        read.complete();
        Ok(result)
    }

    // formal: open — Decode the exact document after charging its raw envelope.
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

    // formal: open — Preserve the read count, saturating byte accounting and remaining capacity.
    // formal: open — Charge the exact encoded document length and preserve serialisation refusal.
    pub fn charge_document(&mut self, row: &Document) -> Result<(), TransactionLogError> {
        self.charge(bson::serialize_to_vec(row).map_err(|_| corrupt())?.len())
    }

    // formal: open — Charge the catalog scope bytes after completing the caller’s inspection.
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
