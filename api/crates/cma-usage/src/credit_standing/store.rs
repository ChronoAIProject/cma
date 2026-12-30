//! Durable payer standing and stop-only writes on the caller's transaction.

use super::{
    low_checkpoint, must_pause, observe_answer, observe_hint, refresh_pending, CreditStanding,
    CreditState, StandingEvidence, StandingRead, StandingUpdate,
};
use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Document},
    options::{CollectionOptions, ReadConcern, WriteConcern},
    ClientSession, Collection, Database, IndexModel,
};
use serde::{Deserialize, Serialize};

pub const CREDIT_STANDING_COLLECTION: &str = "account_credit_standing";
const WRITE_ATTEMPTS: usize = 8;
const OWNER_PAGE: i64 = 100;

#[derive(Debug, thiserror::Error)]
pub enum CreditStandingStoreError {
    #[error("could not access retained credit standing")]
    Driver(#[source] mongodb::error::Error),
    #[error("invalid retained credit standing")]
    Invalid,
    #[error("credit standing changed concurrently")]
    Conflict,
}

#[derive(Clone)]
pub struct CreditStandingStore {
    rows: Collection<StandingRow>,
    issuer: String,
    service: String,
}

pub struct LowStandingOwner {
    pub payer: String,
    pub valid_until_ms: u64,
}

pub struct LowStandingPage {
    pub owners: Vec<LowStandingOwner>,
    pub next_after: Option<String>,
}

pub struct PendingStandingPage {
    pub payers: Vec<String>,
    pub next_after: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct PayerKey {
    issuer: String,
    service: String,
    payer: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct StandingRow {
    #[serde(rename = "_id")]
    key: PayerKey,
    version: i64,
    stop_write: i64,
    pending_refresh: bool,
    standing: StandingWire,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct StandingWire {
    highest_revision: u64,
    last: Option<EvidenceWire>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct EvidenceWire {
    revision: u64,
    observed_at_ms: u64,
    valid_until_ms: u64,
    state: StateWire,
    low: bool,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum StateWire {
    NotBilled,
    Normal,
    Restricted,
}

impl CreditStandingStore {
    // formal: no decision — Retain the exact issuer and service and bind the owned collection.
    pub fn new(database: &Database, issuer: String, service: String) -> Self {
        Self {
            rows: database.collection_with_options(
                CREDIT_STANDING_COLLECTION,
                CollectionOptions::builder()
                    .read_concern(ReadConcern::majority())
                    .write_concern(WriteConcern::majority())
                    .build(),
            ),
            issuer,
            service,
        }
    }

    // formal: no decision — Declare the standing payer scan's equality and cursor keys.
    pub fn low_owner_index() -> IndexModel {
        IndexModel::builder()
            .keys(doc! {
                "_id.issuer": 1, "_id.service": 1, "standing.last.low": 1, "_id.payer": 1,
            })
            .options(
                mongodb::options::IndexOptions::builder()
                    .name("credit_standing_low_payer_page".to_owned())
                    .build(),
            )
            .build()
    }

    // formal: no decision — Declare the pending refresh scan's equality and cursor keys.
    pub fn pending_owner_index() -> IndexModel {
        IndexModel::builder()
            .keys(doc! { "_id.issuer": 1, "_id.service": 1, "pending_refresh": 1, "_id.payer": 1 })
            .options(
                mongodb::options::IndexOptions::builder()
                    .name("credit_standing_pending_payer_page".to_owned())
                    .build(),
            )
            .build()
    }

    // formal: blocked — MongoDB majority read provides the typed payer row.
    pub async fn read(&self, payer: &str) -> Result<CreditStanding, CreditStandingStoreError> {
        let key = self.key(payer);
        self.rows
            .find_one(doc! { "_id": &key })
            .await
            .map_err(CreditStandingStoreError::Driver)?
            .map_or_else(|| Ok(CreditStanding::default()), |row| row.read(&key))
    }

    // formal: blocked — MongoDB ClientSession reads the typed payer row in the caller's transaction.
    pub async fn read_in_session(
        &self,
        session: &mut ClientSession,
        payer: &str,
    ) -> Result<CreditStanding, CreditStandingStoreError> {
        let key = self.key(payer);
        self.rows
            .find_one(doc! { "_id": &key })
            .session(session)
            .await
            .map_err(CreditStandingStoreError::Driver)?
            .map_or_else(|| Ok(CreditStanding::default()), |row| row.read(&key))
    }

    // formal: blocked — MongoDB ClientSession reads the latest retained row. may_start and must_pause distinguish Unknown.
    pub async fn unknown_in_session(
        &self,
        session: &mut ClientSession,
        payer: &str,
    ) -> Result<StandingRead, CreditStandingStoreError> {
        self.read_in_session(session, payer)
            .await
            .map(StandingRead::Unknown)
    }

    // formal: blocked — MongoDB conditional replacement applies observe_hint and retries a lost race.
    pub async fn record_hint(
        &self,
        payer: &str,
        revision: u64,
    ) -> Result<CreditStanding, CreditStandingStoreError> {
        self.record_hint_with(payer, revision, None).await
    }

    // formal: blocked — MongoDB ClientSession applies observe_hint after the caller's subject guard.
    pub async fn record_hint_in_session(
        &self,
        session: &mut ClientSession,
        payer: &str,
        revision: u64,
    ) -> Result<CreditStanding, CreditStandingStoreError> {
        self.record_hint_with(payer, revision, Some(session)).await
    }

    // formal: blocked — MongoDB snapshot and conditional write apply observe_hint in the caller's session.
    async fn record_hint_with(
        &self,
        payer: &str,
        revision: u64,
        mut session: Option<&mut ClientSession>,
    ) -> Result<CreditStanding, CreditStandingStoreError> {
        let key = self.key(payer);
        for _ in 0..WRITE_ATTEMPTS {
            let (row, previous) = self.current(&key, session.as_deref_mut()).await?;
            let next = observe_hint(previous, revision);
            if next == previous
                || self
                    .replace(&key, row, next, session.as_deref_mut())
                    .await?
            {
                return Ok(next);
            }
            if session.is_some() {
                break;
            }
        }
        Err(CreditStandingStoreError::Conflict)
    }

    // formal: blocked — MongoDB conditional replacement applies observe_answer to the latest retained row.
    pub async fn record_answer(
        &self,
        payer: &str,
        evidence: StandingEvidence,
        now_ms: u64,
    ) -> Result<StandingUpdate, CreditStandingStoreError> {
        self.record_answer_with(payer, evidence, now_ms, None).await
    }

    // formal: blocked — MongoDB ClientSession applies observe_answer after the caller's subject guard.
    pub async fn record_answer_in_session(
        &self,
        session: &mut ClientSession,
        payer: &str,
        evidence: StandingEvidence,
        now_ms: u64,
    ) -> Result<StandingUpdate, CreditStandingStoreError> {
        self.record_answer_with(payer, evidence, now_ms, Some(session))
            .await
    }

    // formal: blocked — MongoDB snapshot and conditional write apply observe_answer in the caller's session.
    async fn record_answer_with(
        &self,
        payer: &str,
        evidence: StandingEvidence,
        now_ms: u64,
        mut session: Option<&mut ClientSession>,
    ) -> Result<StandingUpdate, CreditStandingStoreError> {
        let key = self.key(payer);
        for _ in 0..WRITE_ATTEMPTS {
            let (row, previous) = self.current(&key, session.as_deref_mut()).await?;
            let outcome = observe_answer(previous, evidence, now_ms);
            let StandingUpdate::Stored(next) = outcome else {
                return Ok(outcome);
            };
            if next == previous
                || self
                    .replace(&key, row, next, session.as_deref_mut())
                    .await?
            {
                return Ok(outcome);
            }
            if session.is_some() {
                break;
            }
        }
        Err(CreditStandingStoreError::Conflict)
    }

    // formal: blocked — MongoDB ClientSession applies the must_pause authority against the same payer row.
    pub async fn fence_credit_stop_in_session(
        &self,
        session: &mut ClientSession,
        payer: &str,
        standing: StandingRead,
        now_ms: u64,
    ) -> Result<bool, CreditStandingStoreError> {
        if !must_pause(true, standing, now_ms) {
            return Ok(false);
        }
        let StandingRead::Refreshed(CreditStanding {
            last: Some(answer), ..
        }) = standing
        else {
            return Ok(false);
        };
        let key = self.key(payer);
        let result = self
            .rows
            .update_one(
                doc! {
                    "_id": key,
                    "standing.highest_revision": mongo_number(answer.revision)?,
                    "standing.last.revision": mongo_number(answer.revision)?,
                    "standing.last.state": "restricted",
                    "standing.last.observed_at_ms": mongo_number(answer.observed_at_ms)?,
                    "standing.last.valid_until_ms": mongo_number(answer.valid_until_ms)?,
                "stop_write": {"$gte": 0_i64, "$lt": i64::MAX},
                },
                doc! { "$inc": { "stop_write": 1_i64 } },
            )
            .session(session)
            .await
            .map_err(CreditStandingStoreError::Driver)?;
        Ok(result.matched_count == 1)
    }

    // formal: blocked — MongoDB enumerates bounded payer rows, each passed to low_checkpoint.
    pub async fn low_owner_page(
        &self,
        after: &str,
        now_ms: u64,
    ) -> Result<LowStandingPage, CreditStandingStoreError> {
        let mut cursor = self.rows
            .find(doc! {
                "_id.issuer": &self.issuer, "_id.service": &self.service, "_id.payer": { "$gt": after },
                "standing.last.low": true, "standing.last.valid_until_ms": { "$gt": mongo_number(now_ms)? },
            })
            .sort(doc! {"_id.payer": 1})
            .limit(OWNER_PAGE)
            .await
            .map_err(CreditStandingStoreError::Driver)?;
        let mut owners = Vec::new();
        let mut last = None;
        let mut count = 0;
        while let Some(row) = cursor
            .try_next()
            .await
            .map_err(CreditStandingStoreError::Driver)?
        {
            let standing = row.read(&self.key(&row.key.payer))?;
            if low_checkpoint(standing, now_ms) {
                if let Some(answer) = standing.last {
                    owners.push(LowStandingOwner {
                        payer: row.key.payer.clone(),
                        valid_until_ms: answer.valid_until_ms,
                    });
                }
            }
            last = Some(row.key.payer);
            count += 1;
        }
        Ok(LowStandingPage {
            owners,
            next_after: if count == OWNER_PAGE { last } else { None },
        })
    }

    // formal: blocked — MongoDB enumerates candidate pending rows and refresh_pending checks the retained evidence.
    pub async fn pending_owner_page(
        &self,
        after: &str,
    ) -> Result<PendingStandingPage, CreditStandingStoreError> {
        let mut cursor = self.rows.find(doc! {
            "_id.issuer": &self.issuer, "_id.service": &self.service, "_id.payer": { "$gt": after },
            "pending_refresh": true,
        }).sort(doc! {"_id.payer": 1}).limit(OWNER_PAGE).await.map_err(CreditStandingStoreError::Driver)?;
        let mut payers = Vec::new();
        let mut last = None;
        let mut count = 0;
        while let Some(row) = cursor
            .try_next()
            .await
            .map_err(CreditStandingStoreError::Driver)?
        {
            let standing = row.read(&self.key(&row.key.payer))?;
            if refresh_pending(standing) {
                payers.push(row.key.payer.clone());
            }
            last = Some(row.key.payer);
            count += 1;
        }
        Ok(PendingStandingPage {
            payers,
            next_after: if count == OWNER_PAGE { last } else { None },
        })
    }

    // formal: no decision — Project the exact configured issuer, service and requested payer.
    fn key(&self, payer: &str) -> Document {
        doc! { "issuer": &self.issuer, "service": &self.service, "payer": payer }
    }

    // formal: blocked — MongoDB reads the payer's current typed row for observe_hint or observe_answer.
    async fn current(
        &self,
        key: &Document,
        session: Option<&mut ClientSession>,
    ) -> Result<(Option<StandingRow>, CreditStanding), CreditStandingStoreError> {
        let read = self.rows.find_one(doc! { "_id": key });
        let row = match session {
            Some(session) => read.session(session).await,
            None => read.await,
        }
        .map_err(CreditStandingStoreError::Driver)?;
        let current = row
            .as_ref()
            .map(|row| row.read(key))
            .transpose()?
            .unwrap_or_default();
        Ok((row, current))
    }

    // formal: blocked — MongoDB guarded replacement applies the result of observe_hint or observe_answer.
    async fn replace(
        &self,
        key: &Document,
        previous: Option<StandingRow>,
        next: CreditStanding,
        session: Option<&mut ClientSession>,
    ) -> Result<bool, CreditStandingStoreError> {
        let (guard, version, stop_write) = match &previous {
            Some(row) => (
                doc! { "_id": key, "version": row.version, "stop_write": row.stop_write },
                row.version
                    .checked_add(1)
                    .ok_or(CreditStandingStoreError::Invalid)?,
                row.stop_write,
            ),
            None => (doc! { "_id": key, "version": {"$exists":false} }, 1, 0),
        };
        let key = mongodb::bson::deserialize_from_document(key.clone())
            .map_err(|_| CreditStandingStoreError::Invalid)?;
        let row = StandingRow {
            key,
            version,
            stop_write,
            pending_refresh: refresh_pending(next),
            standing: next.into(),
        };
        let write = self.rows.replace_one(guard, row).upsert(previous.is_none());
        let result = match session {
            Some(session) => write.session(session).await,
            None => write.await,
        };
        match result {
            Ok(result) => Ok(result.matched_count == 1 || result.upserted_id.is_some()),
            // MongoDB DuplicateKey, Error Codes reference. Another first writer won.
            Err(error) if previous.is_none() && duplicate_key(&error) => Ok(false),
            Err(error) => Err(CreditStandingStoreError::Driver(error)),
        }
    }
}

impl StandingRow {
    fn read(&self, key: &Document) -> Result<CreditStanding, CreditStandingStoreError> {
        let actual = mongodb::bson::serialize_to_document(&self.key)
            .map_err(|_| CreditStandingStoreError::Invalid)?;
        if actual != *key || self.version <= 0 || self.stop_write < 0 {
            return Err(CreditStandingStoreError::Invalid);
        }
        Ok(CreditStanding {
            highest_revision: self.standing.highest_revision,
            last: self.standing.last.as_ref().map(StandingEvidence::from),
        })
    }
}

impl From<&EvidenceWire> for StandingEvidence {
    fn from(evidence: &EvidenceWire) -> Self {
        Self {
            revision: evidence.revision,
            observed_at_ms: evidence.observed_at_ms,
            valid_until_ms: evidence.valid_until_ms,
            state: match evidence.state {
                StateWire::NotBilled => CreditState::NotBilled,
                StateWire::Normal => CreditState::Normal,
                StateWire::Restricted => CreditState::Restricted,
            },
            low: evidence.low,
        }
    }
}

impl From<CreditStanding> for StandingWire {
    fn from(standing: CreditStanding) -> Self {
        Self {
            highest_revision: standing.highest_revision,
            last: standing.last.map(|evidence| EvidenceWire {
                revision: evidence.revision,
                observed_at_ms: evidence.observed_at_ms,
                valid_until_ms: evidence.valid_until_ms,
                state: match evidence.state {
                    CreditState::NotBilled => StateWire::NotBilled,
                    CreditState::Normal => StateWire::Normal,
                    CreditState::Restricted => StateWire::Restricted,
                },
                low: evidence.low,
            }),
        }
    }
}

fn mongo_number(value: u64) -> Result<i64, CreditStandingStoreError> {
    i64::try_from(value).map_err(|_| CreditStandingStoreError::Invalid)
}

fn duplicate_key(error: &mongodb::error::Error) -> bool {
    use mongodb::error::{ErrorKind, WriteFailure};
    matches!(error.kind.as_ref(), ErrorKind::Write(WriteFailure::WriteError(error)) if error.code == 11000)
}
