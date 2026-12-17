//! Deployment-wide request budgets, serialized by MongoDB and its clock.
use layer2_core::StoreError;
use mongodb::{
    bson::{doc, oid::ObjectId, Document},
    error::{ErrorKind, WriteFailure},
    options::{IndexOptions, ReturnDocument},
    Collection, Database, IndexModel,
};
use std::time::Duration;

pub(crate) const COLLECTION: &str = "request_rate_limits";

pub(crate) struct MongoRequestLimits {
    limits: Collection<Document>,
    #[cfg(test)]
    test_clock_millis: Option<i64>,
}

impl MongoRequestLimits {
    #[cfg(test)]
    pub(crate) async fn open(database: &Database) -> Result<Self, StoreError> {
        Self::prepare_schema(database).await?;
        Ok(Self::handles(database))
    }

    pub(super) async fn prepare_schema(database: &Database) -> Result<(), StoreError> {
        super::schema::ensure_collections(database, &[COLLECTION]).await?;
        let rows: mongodb::Collection<Document> =
            crate::store::durability::majority_collection(database, COLLECTION);
        crate::store::schema::startup_indexes(
            &rows,
            [IndexModel::builder()
                .keys(doc! { "expires_at": 1 })
                .options(IndexOptions::builder().expire_after(Duration::ZERO).build())
                .build()],
        )
        .await
        .map_err(unavailable)
    }

    pub(super) fn handles(database: &Database) -> Self {
        let limits = crate::store::durability::majority_collection(database, COLLECTION);
        Self {
            limits,
            #[cfg(test)]
            test_clock_millis: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn set_test_clock_millis(&mut self, millis: i64) {
        self.test_clock_millis = Some(millis);
    }

    /// GCRA with one minute's burst. Returns a retry delay on exhaustion.
    /// Missing keys are created and admitted by the same atomic path.
    /// Database failures never fall back to a fresh process-local allowance.
    pub(crate) async fn check(
        &self,
        key: &str,
        per_minute: u32,
    ) -> Result<Option<u64>, StoreError> {
        self.charge(key, per_minute, 1).await
    }

    /// Reserve credits atomically before a process can spend them locally.
    pub(crate) async fn charge(
        &self,
        key: &str,
        per_minute: u32,
        tokens: u32,
    ) -> Result<Option<u64>, StoreError> {
        // Preserve the established command's BSON integer width when the
        // separate lifecycle policy is disabled.
        self.charge_gcra(
            key,
            per_minute.max(1),
            per_minute.max(1),
            tokens,
            mongodb::bson::Bson::Int32(120_000),
            None,
        )
        .await
    }

    pub(crate) async fn charge_prepaid(
        &self,
        key: &str,
        per_minute: u32,
        tokens: u32,
    ) -> Result<Option<u64>, StoreError> {
        // Keep the readback causally after the write, even when the primary
        // returned before the majority commit point caught up.
        let mut session = self
            .limits
            .client()
            .start_session()
            .await
            .map_err(unavailable)?;
        self.charge_gcra(
            key,
            per_minute.max(1),
            per_minute.max(1),
            tokens,
            mongodb::bson::Bson::Int32(120_000),
            Some(&mut session),
        )
        .await
    }

    /// Independent burst and refill rate for lifecycle containment. Existing
    /// tiers retain their minute-sized burst through `charge` above.
    pub(crate) async fn charge_with_burst(
        &self,
        key: &str,
        per_minute: u32,
        burst: u32,
        tokens: u32,
    ) -> Result<Option<u64>, StoreError> {
        if per_minute == 0 {
            return Err(StoreError::Malformed(
                "invalid request budget charge".into(),
            ));
        }
        // A bucket must not expire while it still owes refill time, including
        // independently configured bursts that exceed a minute's allowance.
        let interval = i64::from(60_000_u32.div_ceil(per_minute));
        let retention = (interval * i64::from(burst) + 60_000).max(120_000);
        self.charge_gcra(key, per_minute, burst, tokens, retention.into(), None)
            .await
    }

    async fn charge_gcra(
        &self,
        key: &str,
        per_minute: u32,
        burst: u32,
        tokens: u32,
        retention: mongodb::bson::Bson,
        mut prepaid: Option<&mut mongodb::ClientSession>,
    ) -> Result<Option<u64>, StoreError> {
        if tokens == 0 || tokens > burst {
            return Err(StoreError::Malformed(
                "invalid request budget charge".into(),
            ));
        }
        let interval = i64::from(60_000_u32.div_ceil(per_minute));
        let tolerance = interval * i64::from(burst - tokens);
        let increment = interval * i64::from(tokens);
        // Admission and its returned preimage must use the same clock.
        // Returning computed wait_ms avoids persisting a decision sidecar.
        let clock = doc! { "$toLong": "$$NOW" };
        #[cfg(test)]
        let clock = self
            .test_clock_millis
            .map_or(clock, |millis| doc! { "$literal": millis });
        let boundary = doc! { "$add": [clock.clone(), tolerance] };
        let eligible = doc! { "$lte": [{ "$ifNull": ["$tat", 0_i64] }, boundary.clone()] };
        let next_tat = doc! {
            "$add": [{ "$max": [{ "$ifNull": ["$tat", 0_i64] }, clock] }, increment]
        };
        let expires_at = doc! {
            "$max": [{ "$add": ["$$NOW", retention] }, { "$toDate": next_tat.clone() }]
        };
        let mut fields = doc! {
            "document_schema_version": { "$ifNull": ["$document_schema_version", 1_i32] },
            "tat": { "$cond": [eligible.clone(), next_tat, "$tat"] },
            // Retain idle buckets for two minutes and outstanding debt until it clears.
            "expires_at": { "$cond": [eligible.clone(), expires_at, "$expires_at"] },
        };
        let receipt = prepaid.as_ref().map(|_| ObjectId::new());
        if let Some(id) = receipt {
            fields.insert(
                "last_prepaid_charge",
                doc! {
                    "$cond": [eligible, id, "$last_prepaid_charge"]
                },
            );
        }
        for _ in 0..8 {
            let write = self
                .limits
                .find_one_and_update(
                    doc! { "_id": key },
                    vec![doc! {
                        "$set": fields.clone()
                    }],
                )
                .upsert(true)
                .return_document(ReturnDocument::Before)
                .projection(doc! { "_id": 0, "wait_ms": { "$max": [0_i64, {
                    "$subtract": [{ "$ifNull": ["$tat", 0_i64] }, boundary.clone()]
                }] } });
            let result = match prepaid.as_deref_mut() {
                Some(session) => write.session(session).await,
                None => write.await,
            };
            let row = match result {
                Ok(None) => return Ok(None), // The new bucket was admitted atomically.
                Ok(Some(row)) => row,
                Err(error) if super::sandbox_mongo::is_duplicate_key(&error) => continue,
                Err(error)
                    if matches!(
                        error.kind.as_ref(),
                        ErrorKind::Write(WriteFailure::WriteConcernError(_))
                    ) =>
                {
                    // Never re-debit an ambiguous reservation. Only the exact
                    // accepted charge, still visible to a majority, can pay for it.
                    if let (Some(id), Some(session)) = (receipt, prepaid) {
                        let confirmed = self
                            .limits
                            .find_one(doc! {
                                "_id": key, "last_prepaid_charge": id
                            })
                            .projection(doc! { "_id": 1 })
                            .max_time(Duration::from_millis(500))
                            .session(session)
                            .await;
                        if matches!(confirmed, Ok(Some(_))) {
                            tracing::info!(
                                reason = "write_concern_confirmed",
                                "shared request budget confirmed"
                            );
                            return Ok(None);
                        }
                    }
                    return Err(unavailable(error));
                }
                Err(error) => return Err(unavailable(error)),
            };
            let wait = row
                .get_i64("wait_ms")
                .or_else(|_| row.get_i32("wait_ms").map(i64::from))
                .map_err(|_| {
                    tracing::warn!(reason = "invalid_wait", "shared request budget unavailable");
                    StoreError::Malformed("invalid request budget".into())
                })?;
            return Ok((wait > 0).then(|| (wait as u64).div_ceil(1000)));
        }
        tracing::warn!(
            reason = "insert_contention",
            "shared request budget unavailable"
        );
        Err(StoreError::Unavailable("request budget contention".into()))
    }
}

fn unavailable(error: mongodb::error::Error) -> StoreError {
    let code = super::member_write_diagnostics::driver_code(&error);
    let reason = match error.kind.as_ref() {
        ErrorKind::Io(e) if e.kind() == std::io::ErrorKind::TimedOut => "io_timeout",
        ErrorKind::Io(_) => "io",
        ErrorKind::ServerSelection { .. } => "server_selection",
        ErrorKind::ConnectionPoolCleared { .. } => "connection_pool_cleared",
        ErrorKind::Write(WriteFailure::WriteConcernError(_)) => "write_concern",
        _ if code == Some(112) => "write_conflict",
        ErrorKind::Write(_) => "write",
        ErrorKind::Command(_) => "command",
        _ => "driver",
    };
    tracing::warn!(
        reason,
        mongo_code = code,
        "shared request budget unavailable"
    );
    StoreError::Unavailable(format!("request budget: {reason}"))
}

#[cfg(test)]
#[path = "request_limits_tests.rs"]
mod tests;
