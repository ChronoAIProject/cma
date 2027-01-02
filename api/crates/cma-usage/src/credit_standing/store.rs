//! Durable payer standing and stop-only writes on the caller's transaction.

use super::{
    exhaustion_notice, low_checkpoint, notice_clock_write, observe_answer, observe_hint,
    pause_episode, refresh_pending,
    storage_rules::{
        credit_standing_insert_race, credit_standing_number, credit_standing_to_wire,
        credit_stored_row, EvidenceWire, StandingWire, StateWire,
    },
    CreditStanding, StandingEvidence, StandingRead, StandingUpdate,
};
use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Document},
    options::{CollectionOptions, ReadConcern, WriteConcern},
    ClientSession, Collection, Database, IndexModel,
};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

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

pub struct StagedExhaustionNotice {
    pub payer: String,
    pub issuer: String,
    pub service: String,
    pub restricted_since_revision: u64,
}

#[derive(Deserialize)]
struct PersonNoticeClock {
    last_credit_notice_ms: u64,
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
    #[serde(with = "StandingWireSerde")]
    standing: StandingWire,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_exhaustion_episode: Option<u64>,
}

#[derive(Deserialize, Serialize)]
#[serde(remote = "StandingWire", rename = "StandingWire", deny_unknown_fields)]
struct StandingWireSerde {
    highest_revision: u64,
    last: Option<EvidenceWire>,
}

#[derive(Deserialize, Serialize)]
#[serde(remote = "EvidenceWire", rename = "EvidenceWire", deny_unknown_fields)]
struct EvidenceWireSerde {
    revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    restricted_since_revision: Option<u64>,
    #[serde(default)]
    exhausted_credit: bool,
    observed_at_ms: u64,
    valid_until_ms: u64,
    #[serde(with = "StateWireSerde")]
    state: StateWire,
    low: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(remote = "StateWire", rename = "StateWire", rename_all = "snake_case")]
enum StateWireSerde {
    NotBilled,
    Normal,
    Restricted,
}

impl Serialize for EvidenceWire {
    // formal: no decision — Encode the exact stored evidence fields through the Serde definition.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        EvidenceWireSerde::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for EvidenceWire {
    // formal: no decision — Decode the exact stored evidence fields through the Serde definition.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        EvidenceWireSerde::deserialize(deserializer)
    }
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

    // formal: blocked — Read the standing under the exact issuer, service and payer key. | MongoDB majority read and BSON decoder | Validate the retained record and use the default if the row is absent. | durable_hint_and_newer_answer_fence_a_credit_stop_on_an_independent_client
    pub async fn read(&self, payer: &str) -> Result<CreditStanding, CreditStandingStoreError> {
        let key = self.key(payer);
        self.rows
            .find_one(doc! { "_id": &key })
            .await
            .map_err(CreditStandingStoreError::Driver)?
            .map_or_else(|| Ok(CreditStanding::default()), |row| row.read(&key))
    }

    // formal: blocked — Read standing under the exact key in the caller's transaction. | MongoDB session and BSON decoder | Validate the snapshot row and use the default if the row is absent. | durable_hint_and_newer_answer_fence_a_credit_stop_on_an_independent_client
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

    // formal: blocked — Return the snapshot standing as Unknown when fresh evidence is absent. | MongoDB session read | Keep the exact retained evidence without presenting it as refreshed to must_pause. | durable_hint_and_newer_answer_fence_a_credit_stop_on_an_independent_client
    pub async fn unknown_in_session(
        &self,
        session: &mut ClientSession,
        payer: &str,
    ) -> Result<StandingRead, CreditStandingStoreError> {
        self.read_in_session(session, payer)
            .await
            .map(StandingRead::Unknown)
    }

    // formal: blocked — Record the payer's latest hint through the standalone guarded writer. | MongoDB snapshot and conditional replacement | Use observe_hint on the current row and retry a lost replacement outside a borrowed session. | durable_hint_and_newer_answer_fence_a_credit_stop_on_an_independent_client
    pub async fn record_hint(
        &self,
        payer: &str,
        revision: u64,
    ) -> Result<CreditStanding, CreditStandingStoreError> {
        self.record_hint_with(payer, revision, None).await
    }

    // formal: blocked — Record a hint without leaving the caller's transaction. | MongoDB session read and write | Use observe_hint on the retained row and leave commit or abort to the caller. | durable_hint_and_newer_answer_fence_a_credit_stop_on_an_independent_client
    pub async fn record_hint_in_session(
        &self,
        session: &mut ClientSession,
        payer: &str,
        revision: u64,
    ) -> Result<CreditStanding, CreditStandingStoreError> {
        self.record_hint_with(payer, revision, Some(session)).await
    }

    // formal: blocked — Apply the hint to the retained payer row. | MongoDB snapshot and guarded replacement | Return an unchanged observe_hint result without a write and retry only when the writer owns the read context. | durable_hint_and_newer_answer_fence_a_credit_stop_on_an_independent_client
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
                    .replace(&key, row, next, None, session.as_deref_mut())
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

    // formal: blocked — Record an answer through the standalone guarded writer. | MongoDB snapshot and conditional replacement | Use observe_answer on the retained payer row and return the outcome without staging a notice. | durable_hint_and_newer_answer_fence_a_credit_stop_on_an_independent_client
    pub async fn record_answer(
        &self,
        payer: &str,
        evidence: StandingEvidence,
        now_ms: u64,
    ) -> Result<StandingUpdate, CreditStandingStoreError> {
        self.record_answer_with(payer, evidence, now_ms, None, false)
            .await
            .map(|(answer, _)| answer)
    }

    // formal: blocked — Record an answer in the caller's transaction. | MongoDB session read and write | Use observe_answer on the snapshot row and return the outcome without staging a notice. | durable_hint_and_newer_answer_fence_a_credit_stop_on_an_independent_client
    pub async fn record_answer_in_session(
        &self,
        session: &mut ClientSession,
        payer: &str,
        evidence: StandingEvidence,
        now_ms: u64,
    ) -> Result<StandingUpdate, CreditStandingStoreError> {
        self.record_answer_with(payer, evidence, now_ms, Some(session), false)
            .await
            .map(|(answer, _)| answer)
    }

    /// Stage the notice clock and episode latch on the same transaction as the answer.
    /// A caller that receives a notice must write it in this session before committing.
    // formal: core — Forward the supplied session to observe_answer with notice staging enabled. | credit_standing::observe_answer
    pub async fn record_answer_for_notice_in_session(
        &self,
        session: &mut ClientSession,
        payer: &str,
        evidence: StandingEvidence,
        now_ms: u64,
    ) -> Result<(StandingUpdate, Option<StagedExhaustionNotice>), CreditStandingStoreError> {
        self.record_answer_with(payer, evidence, now_ms, Some(session), true)
            .await
    }

    // formal: blocked — Save the standing outcome and optional episode together. | MongoDB snapshot and guarded replacement | Use observe_answer on the retained row, preserve rejected outcomes and stage a notice only on the requested session path. | exhaustion_notice_latch_is_atomic_and_global_to_payer
    async fn record_answer_with(
        &self,
        payer: &str,
        evidence: StandingEvidence,
        now_ms: u64,
        mut session: Option<&mut ClientSession>,
        stage_notice: bool,
    ) -> Result<(StandingUpdate, Option<StagedExhaustionNotice>), CreditStandingStoreError> {
        let key = self.key(payer);
        for _ in 0..WRITE_ATTEMPTS {
            let (row, previous) = self.current(&key, session.as_deref_mut()).await?;
            let outcome = observe_answer(previous, evidence, now_ms);
            let StandingUpdate::Stored(next) = outcome else {
                return Ok((outcome, None));
            };
            let episode = if stage_notice {
                self.stage_exhaustion_notice(
                    session
                        .as_deref_mut()
                        .ok_or(CreditStandingStoreError::Invalid)?,
                    payer,
                    outcome,
                    row.as_ref().and_then(|row| row.last_exhaustion_episode),
                    now_ms,
                )
                .await?
            } else {
                None
            };
            if (next == previous && episode.is_none())
                || self
                    .replace(&key, row, next, episode, session.as_deref_mut())
                    .await?
            {
                return Ok((
                    outcome,
                    episode.map(|restricted_since_revision| StagedExhaustionNotice {
                        payer: payer.to_owned(),
                        issuer: self.issuer.clone(),
                        service: self.service.clone(),
                        restricted_since_revision,
                    }),
                ));
            }
            if session.is_some() {
                break;
            }
        }
        Err(CreditStandingStoreError::Conflict)
    }

    // formal: core — Apply exhaustion_notice and release its exact episode only after notice_clock_write accepts the driver result. | credit_standing::episode::notice_clock_write
    async fn stage_exhaustion_notice(
        &self,
        session: &mut ClientSession,
        payer: &str,
        outcome: StandingUpdate,
        last_episode: Option<u64>,
        now_ms: u64,
    ) -> Result<Option<u64>, CreditStandingStoreError> {
        if exhaustion_notice(outcome, last_episode, None, now_ms).is_none() {
            return Ok(None);
        }
        let key = doc! {"issuer": &self.issuer, "payer": payer, "credit_notice_clock": true};
        let clocks = self.rows.clone_with_type::<PersonNoticeClock>();
        let last = clocks
            .find_one(doc! {"_id": &key})
            .session(&mut *session)
            .await
            .map_err(CreditStandingStoreError::Driver)?
            .map(|row| row.last_credit_notice_ms);
        let Some(episode) = exhaustion_notice(outcome, last_episode, last, now_ms) else {
            return Ok(None);
        };
        let mut filter = doc! {"_id": &key};
        filter.insert(
            "last_credit_notice_ms",
            match last {
                Some(previous) => mongodb::bson::Bson::Int64(mongo_number(previous)?),
                None => mongodb::bson::Bson::Document(doc! {"$exists": false}),
            },
        );
        let write = clocks
            .update_one(
                filter,
                doc! {"$set": {"last_credit_notice_ms": mongo_number(now_ms)?}},
            )
            .upsert(last.is_none())
            .session(session)
            .await
            .map_err(CreditStandingStoreError::Driver)?;
        notice_clock_write(episode, write.matched_count, write.upserted_id.is_some())
            .map(Some)
            .ok_or(CreditStandingStoreError::Conflict)
    }

    // formal: blocked — Fence Credit Stop on the exact still-current restriction episode. | MongoDB guarded session update | Apply pause_episode and require one matching row with the original revision, episode and validity times. | durable_hint_and_newer_answer_fence_a_credit_stop_on_an_independent_client
    pub async fn fence_credit_stop_in_session(
        &self,
        session: &mut ClientSession,
        payer: &str,
        standing: StandingRead,
        now_ms: u64,
    ) -> Result<bool, CreditStandingStoreError> {
        let Some(episode) = pause_episode(true, standing, now_ms) else {
            return Ok(false);
        };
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
                    "standing.last.restricted_since_revision": mongo_number(episode)?,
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

    // formal: blocked — Read one bounded page of candidate low-standing rows. | MongoDB cursor and BSON decoder | Apply low_checkpoint to each actual row and advance from the last row consumed. | durable_hint_and_newer_answer_fence_a_credit_stop_on_an_independent_client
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

    // formal: blocked — Read one bounded page of candidate pending payer rows. | MongoDB cursor and BSON decoder | Apply refresh_pending to each actual row and advance from the last row consumed. | durable_hint_and_newer_answer_fence_a_credit_stop_on_an_independent_client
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

    // formal: blocked — Load the current typed row for the exact payer key. | MongoDB read and BSON decoder | Use the supplied session when present and return default standing for a missing row. | durable_hint_and_newer_answer_fence_a_credit_stop_on_an_independent_client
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

    // formal: blocked — Save standing under the original version and stop-write guard. | MongoDB conditional write and BSON codec | Retain the stop counter and previous notice episode unless the caller staged a new episode. | durable_hint_and_newer_answer_fence_a_credit_stop_on_an_independent_client
    async fn replace(
        &self,
        key: &Document,
        previous: Option<StandingRow>,
        next: CreditStanding,
        notice_episode: Option<u64>,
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
        let last_exhaustion_episode = notice_episode.or_else(|| {
            previous
                .as_ref()
                .and_then(|row| row.last_exhaustion_episode)
        });
        let row = StandingRow {
            key,
            version,
            stop_write,
            pending_refresh: refresh_pending(next),
            standing: credit_standing_to_wire(next),
            last_exhaustion_episode,
        };
        let write = self.rows.replace_one(guard, row).upsert(previous.is_none());
        let result = match session {
            Some(session) => write.session(session).await,
            None => write.await,
        };
        match result {
            Ok(result) => Ok(result.matched_count == 1 || result.upserted_id.is_some()),
            // MongoDB DuplicateKey, Error Codes reference. Another first writer won.
            Err(error) if duplicate_key(previous.is_none(), error.kind.as_ref()) => Ok(false),
            Err(error) => Err(CreditStandingStoreError::Driver(error)),
        }
    }
}

impl StandingRow {
    // formal: core — Compare the serialized BSON key before qualifying the signed coordinates and retained standing. | credit_standing::storage_rules::credit_stored_row
    fn read(&self, key: &Document) -> Result<CreditStanding, CreditStandingStoreError> {
        let actual = mongodb::bson::serialize_to_document(&self.key)
            .map_err(|_| CreditStandingStoreError::Invalid)?;
        credit_stored_row(actual == *key, self.version, self.stop_write, &self.standing)
            .ok_or(CreditStandingStoreError::Invalid)
    }
}

// formal: core — Use the exact signed BSON number for a valid stored coordinate. | credit_standing::storage_rules::credit_standing_number
fn mongo_number(value: u64) -> Result<i64, CreditStandingStoreError> {
    credit_standing_number(value).ok_or(CreditStandingStoreError::Invalid)
}

// formal: blocked — MongoDB ErrorKind and WriteFailure provide the opaque write-error subtype and code to credit_standing::storage_rules::credit_standing_insert_race. | credit_standing::store::storage_boundary_tests::only_the_real_write_duplicate_qualifies_during_insert
fn duplicate_key(inserting: bool, kind: &mongodb::error::ErrorKind) -> bool {
    use mongodb::error::{ErrorKind, WriteFailure};
    let write_error_code = match kind {
        ErrorKind::Write(WriteFailure::WriteError(error)) => Some(error.code),
        _ => None,
    };
    credit_standing_insert_race(inserting, write_error_code)
}

#[cfg(test)]
mod storage_boundary_tests;
