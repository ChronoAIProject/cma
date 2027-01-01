//! Bounded snapshot reads through complete indexes, with no authority to write.

use std::{collections::BTreeMap, time::Duration};

use cma_runtime_wire::runtime_ledger_collection::{CollectionRequest, MAX_COLLECTION_DEPENDENCIES};
use mongodb::{bson::Document, options::Hint, ClientSession, Database};
use sha2::{Digest, Sha256};

use crate::{
    ledger_indexes,
    ledger_read_rules::{
        ledger_charge_bytes, ledger_cursor, ledger_digest_frame, ledger_digest_start,
        ledger_lookup, ledger_next_dependency, ledger_read_result, ledger_select_row,
        LedgerByteCharge, LedgerLookup, LedgerQuery,
    },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum CollectionReadRefusal {
    #[error("bounded ledger collection evidence is invalid")]
    InvalidEvidence,
    #[error("bounded ledger collection eligibility is unknown")]
    UnknownEligibility,
    #[error("bounded ledger collection authority changed")]
    StaleAuthority,
    #[error("bounded ledger collection read budget is exhausted")]
    BudgetExceeded,
    #[error("bounded ledger collection authority is unavailable")]
    AuthorityUnavailable,
}
use CollectionReadRefusal::{AuthorityUnavailable, BudgetExceeded, UnknownEligibility};

pub type Result<T> = std::result::Result<T, CollectionReadRefusal>;

const MAX_BYTES: usize = 16 * 1024 * 1024;
const DEPENDENCY_CAPACITY: u32 = MAX_COLLECTION_DEPENDENCIES as u32;
const _: () = assert!(MAX_COLLECTION_DEPENDENCIES <= u32::MAX as usize);

pub struct ReadBudget<'a> {
    db: &'a Database,
    session: &'a mut ClientSession,
    digest: Sha256,
    rows: usize,
    bytes: usize,
    indexes: BTreeMap<String, Vec<Document>>,
}

impl<'a> ReadBudget<'a> {
    // formal: core — Start an empty budget with the live Runtime Wire request fingerprint and the ledger domain label in order. | ledger_read_rules::ledger_digest_start
    pub fn new(
        db: &'a Database,
        session: &'a mut ClientSession,
        request: &CollectionRequest,
    ) -> Self {
        let fingerprint = request.fingerprint().expect("validated request");
        let mut digest = Sha256::new();
        for input in ledger_digest_start(fingerprint.as_bytes()) {
            digest.update(input);
        }
        Self {
            db,
            session,
            digest,
            rows: 0,
            bytes: 0,
            indexes: BTreeMap::new(),
        }
    }

    // formal: core — SHA-256 and formatting supply the completed digest. ledger_read_result binds it, the observed dependency count and the source byte count to their return positions. | ledger_read_rules::ledger_read_result
    pub fn finish(self) -> (String, u64, u64) {
        ledger_read_result(
            format!("{:x}", self.digest.finalize()),
            self.rows,
            self.bytes,
        )
    }

    // formal: core — Return the only row from the exact ID lookup or refuse no row or a second row. | ledger_read_rules::ledger_select_row
    pub async fn one(&mut self, collection: &str, id: &str) -> Result<Document> {
        let rows = self.lookup(LedgerLookup::Id { collection, id }).await?;
        ledger_select_row(rows.first(), rows.get(1))
            .cloned()
            .ok_or(UnknownEligibility)
    }

    // formal: core — Observe both Workspace layouts before selecting their one agreed record. | ledger_read_rules::ledger_select_row
    pub async fn named_workspace(&mut self, sandbox: &str, name: &str) -> Result<Document> {
        self.named(LedgerLookup::Workspace { sandbox, name }).await
    }

    // formal: core — Observe both Worktree layouts for the supplied Workspace before selecting their one agreed record. | ledger_read_rules::ledger_select_row
    pub async fn named_worktree(&mut self, workspace: &str, name: &str) -> Result<Document> {
        self.named(LedgerLookup::Worktree { workspace, name }).await
    }

    // formal: core — Read every Agent from both Worktree layouts in the planned order. | ledger_read_rules::ledger_lookup
    pub async fn agents_for_worktree(&mut self, worktree: &str) -> Result<Vec<Document>> {
        self.lookup(LedgerLookup::Agents { worktree }).await
    }

    // formal: core — Observe BSON equality against the first record and select only when no other record disagrees. | ledger_read_rules::ledger_select_row
    async fn named(&mut self, lookup: LedgerLookup<'_>) -> Result<Document> {
        let rows = self.lookup(lookup).await?;
        let first = rows.first();
        // BSON equality can reject even the first row when a value is NaN.
        let conflict = first.and_then(|first| rows.iter().find(|record| *record != first));
        ledger_select_row(first, conflict)
            .cloned()
            .ok_or(UnknownEligibility)
    }

    // formal: core — Execute the current query followed by the optional legacy query in the supplied snapshot. | ledger_read_rules::ledger_lookup
    async fn lookup(&mut self, lookup: LedgerLookup<'_>) -> Result<Vec<Document>> {
        let plan = ledger_lookup(lookup);
        let mut rows = self.query(plan.current).await?;
        if let Some(legacy) = plan.legacy {
            rows.extend(self.query(legacy).await?);
        }
        Ok(rows)
    }

    // formal: core — MongoDB executes the planned ordered query through a complete index. The ledger cursor and dependency rules bound and charge the returned evidence. | ledger_read_rules::ledger_cursor
    async fn query(&mut self, query: LedgerQuery<'_>) -> Result<Vec<Document>> {
        let mut filter = Document::new();
        let mut index = Document::new();
        filter.insert(query.id.key, query.id.value);
        index.insert(query.id.key, query.ascending);
        if let Some(name) = query.name {
            filter.insert(name.key, name.value);
            index.insert(name.key, query.ascending);
        }
        if let Some(suffix) = query.index_suffix {
            index.insert(suffix, query.ascending);
        }

        let collection = query.collection;
        if !self.indexes.contains_key(collection) {
            let inventory = ledger_indexes::read(self.db, collection)
                .await
                .map_err(|_| AuthorityUnavailable)?;
            for index in &inventory {
                self.account(&format!("index:{collection}"), index)?;
            }
            self.indexes.insert(collection.to_owned(), inventory);
        }
        let name = ledger_indexes::complete_name(&self.indexes[collection], &index)
            .map_err(|_| AuthorityUnavailable)?;
        let cursor_plan = ledger_cursor(self.rows, DEPENDENCY_CAPACITY).ok_or(BudgetExceeded)?;
        let mut sort = Document::new();
        sort.insert(query.sort_key, query.ascending);
        let mut cursor = self
            .db
            .collection::<Document>(collection)
            .find(filter)
            .hint(Hint::Name(name))
            .limit(cursor_plan.limit)
            .max_time(Duration::from_secs(cursor_plan.max_seconds))
            .sort(sort)
            .session(&mut *self.session)
            .await
            .map_err(|_| AuthorityUnavailable)?;
        let mut rows = Vec::new();
        while cursor
            .advance(&mut *self.session)
            .await
            .map_err(|_| AuthorityUnavailable)?
        {
            if ledger_next_dependency(self.rows, DEPENDENCY_CAPACITY).is_none() {
                return Err(BudgetExceeded);
            }
            let document: Document = cursor
                .deserialize_current()
                .map_err(|_| UnknownEligibility)?;
            self.account(collection, &document)?;
            rows.push(document);
        }
        Ok(rows)
    }

    // formal: core — Serialize the BSON observation, apply the row and byte charges and feed the exact length-prefixed evidence to SHA-256. | ledger_read_rules::ledger_charge_bytes
    fn account(&mut self, context: &str, document: &Document) -> Result<()> {
        let next = ledger_next_dependency(self.rows, DEPENDENCY_CAPACITY).ok_or(BudgetExceeded)?;
        let bytes = mongodb::bson::serialize_to_vec(document).map_err(|_| UnknownEligibility)?;
        match ledger_charge_bytes(self.bytes, bytes.len(), MAX_BYTES) {
            LedgerByteCharge::Overflow => return Err(BudgetExceeded),
            LedgerByteCharge::OverLimit(total) => {
                self.bytes = total;
                return Err(BudgetExceeded);
            }
            LedgerByteCharge::Charged(total) => self.bytes = total,
        }
        self.rows = next;
        for (length, value) in ledger_digest_frame(context.as_bytes(), &bytes) {
            self.digest.update(length.to_be_bytes());
            self.digest.update(value);
        }
        Ok(())
    }
}
