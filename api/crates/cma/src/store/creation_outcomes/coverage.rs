use super::*;
use mongodb::{bson::Bson, options::ReturnDocument};

const DAY_MS: i64 = 86_400_000;

fn current_day() -> Document {
    doc! {"$toLong": {"$floor": {"$divide": [{"$toLong": "$$NOW"}, DAY_MS]}}}
}

fn integer_field(row: &Document, field: &str) -> Option<i64> {
    match row.get(field) {
        Some(Bson::Int64(value)) => Some(*value),
        Some(Bson::Int32(value)) => Some(i64::from(*value)),
        _ => None,
    }
}

pub(super) use cma_core_store::creation_startup::CoverageHealth;

impl CreationOutcomes {
    fn coverage_id(&self, epoch: &str) -> String {
        format!("coverage:{}:{epoch}", self.config.deployment)
    }

    fn coverage_hold_id(&self, epoch: &str) -> String {
        format!("coverage-hold:{}:{epoch}", self.config.deployment)
    }

    fn coverage_filter(&self) -> Document {
        doc! {"_id": self.coverage_id(&self.config.epoch), "document_schema_version": VERSION, "first_day": self.config.first_day}
    }

    pub(super) async fn initialize_coverage(
        &self,
        contain_documents: bool,
    ) -> Result<bool, StoreError> {
        if let Some(healthy) = self.confirm_coverage(contain_documents).await? {
            return Ok(healthy);
        }
        // Initialization cannot certify a past day after data loss or restore.
        if self.config.first_day != self.database_day().await? + 1 {
            return Err(StoreError::Malformed(
                "creation coverage must start on the next UTC day".into(),
            ));
        }
        let filter = self.coverage_filter();
        let update = doc! {"$setOnInsert": {
            "document_schema_version": VERSION, "first_day": self.config.first_day,
            "closed_day": self.config.first_day - 1, "admissions": 0_i64,
        }};
        let result = self
            .upsert_coverage("prepareCreationCoverage", filter, update)
            .await;
        if contain_documents && result.as_ref().is_err_and(|error| {
            matches!(error.kind.as_ref(),
                mongodb::error::ErrorKind::Write(mongodb::error::WriteFailure::WriteError(write)) if write.code == 11000)
        }) {
            if let Some(healthy) = self.confirm_coverage(contain_documents).await? {
                return Ok(healthy);
            }
        }
        result.map_err(driver)?;
        Ok(true)
    }

    async fn confirm_coverage(&self, contain_documents: bool) -> Result<Option<bool>, StoreError> {
        match self.read_coverage_health(contain_documents).await? {
            CoverageHealth::Missing => Ok(None),
            CoverageHealth::Healthy => Ok(Some(true)),
            CoverageHealth::Held => Ok(Some(false)),
            CoverageHealth::Invalid => {
                self.persist_hold().await?;
                Ok(Some(false))
            }
        }
    }

    pub(crate) fn has_pending_startup_hold(&self) -> bool {
        self.pending_coverage_hold
    }

    pub(crate) async fn persist_startup_hold(&self) -> Result<(), StoreError> {
        if self.pending_coverage_hold {
            self.persist_hold().await?;
        }
        Ok(())
    }

    async fn persist_hold(&self) -> Result<(), StoreError> {
        // The original certificate remains in place. A successor must still
        // refuse it if a previously future day has since elapsed.
        self.upsert_coverage(
            "holdCreationCoverage",
            doc! {"_id": self.coverage_hold_id(&self.config.epoch)},
            doc! {"$setOnInsert": {"document_schema_version": VERSION}},
        )
        .await
        .map_err(driver)?;
        Ok(())
    }

    async fn upsert_coverage(
        &self,
        operation: &str,
        filter: Document,
        update: Document,
    ) -> mongodb::error::Result<()> {
        let descriptor =
            doc! {(operation):{"collection":COLLECTION,"filter":&filter,"update":&update}};
        cma_service_migrations::effect(&self.database, descriptor, async {
            self.records
                .update_one(filter, update)
                .upsert(true)
                .await
                .map(|_| ())
        })
        .await
    }

    pub(super) async fn read_coverage_health(
        &self,
        contain_documents: bool,
    ) -> Result<CoverageHealth, StoreError> {
        let hold_id = self.coverage_hold_id(&self.config.epoch);
        if self
            .records
            .find_one(doc! {"_id": &hold_id})
            .projection(doc! {"_id": 1})
            .max_time(IO_BUDGET)
            .await
            .map_err(driver)?
            .is_some()
        {
            return Ok(CoverageHealth::Held);
        }
        let filter = if contain_documents {
            doc! {"_id": self.coverage_id(&self.config.epoch)}
        } else {
            self.coverage_filter()
        };
        let row = self
            .records
            .find_one(filter)
            .max_time(IO_BUDGET)
            .await
            .map_err(driver)?;
        let Some(row) = row else {
            return Ok(CoverageHealth::Missing);
        };
        if !contain_documents {
            return Ok(CoverageHealth::Healthy);
        }
        let first_day = self.config.first_day;
        let valid_identity = row.get_i64("first_day").ok() == Some(first_day)
            && integer_field(&row, "admissions").is_some_and(|count| count >= 0)
            && super::super::sandbox_mongo::require_version(&row).is_ok();
        let healthy = valid_identity
            && match integer_field(&row, "closed_day") {
                Some(day) if day == first_day - 1 => true,
                Some(day) if day >= first_day => day <= self.database_day().await? - 2,
                _ => false,
            };
        if healthy {
            Ok(CoverageHealth::Healthy)
        } else {
            schema::log_held_document(COLLECTION, row.get("_id"));
            Ok(CoverageHealth::Invalid)
        }
    }

    async fn database_day(&self) -> Result<i64, StoreError> {
        let clock = self
            .database
            .run_command(doc! {"hello":1, "maxTimeMS":750})
            .await
            .map_err(driver)?;
        let now = clock
            .get_datetime("localTime")
            .map_err(|_| StoreError::Malformed("database clock unavailable".into()))?;
        Ok(now.timestamp_millis().div_euclid(DAY_MS))
    }

    pub(crate) async fn close_elapsed_days(&self) -> Result<(), StoreError> {
        if self.coverage_held {
            return Ok(());
        }
        let mut filter = self.coverage_filter();
        let last_closed = doc! {"$subtract": [current_day(), 2_i64]};
        filter.insert("$expr", doc! {"$lt": ["$closed_day", last_closed.clone()]});
        self.records
            .update_one(filter, vec![doc! {"$set": {"closed_day": last_closed}}])
            .await
            .map_err(driver)?;
        Ok(())
    }

    pub(super) async fn admit_day(
        &self,
        day: i64,
        session: &mut ClientSession,
    ) -> Result<Option<DateTime>, mongodb::error::Error> {
        if self.coverage_held {
            return Ok(None);
        }
        let mut filter = self.coverage_filter();
        filter.insert(
            "$expr",
            doc! {"$and": [
                {"$gte": [day, "$first_day"]}, {"$gt": [day, "$closed_day"]},
                {"$lte": [day, current_day()]}, {"$lte": [current_day(), day + 1]},
            ]},
        );
        let row = self
            .records
            .find_one_and_update(
                filter,
                vec![doc! {"$set": {
                    "admissions": {"$add":["$admissions", 1_i64]}, "admission_clock": "$$NOW"
                }}],
            )
            .return_document(ReturnDocument::After)
            .projection(doc! {"admission_clock":1})
            .max_time(IO_BUDGET)
            .session(session)
            .await?;
        Ok(row.and_then(|row| row.get_datetime("admission_clock").ok().copied()))
    }

    pub(super) async fn is_closed(
        &self,
        records: &Collection<Document>,
        period: &contract::KeyPeriod<'_>,
        session: &mut ClientSession,
    ) -> Result<bool, StatusCode> {
        let filter = if period.epoch == self.config.epoch {
            if self.coverage_held {
                return Ok(false);
            }
            self.coverage_filter()
        } else {
            // A retired epoch's certificate can prove absence only for days
            // that were durably closed while that epoch was configured.
            doc! {"_id":self.coverage_id(period.epoch), "document_schema_version":VERSION}
        };
        // A hold remains authoritative across flag changes and epoch rotation.
        if records
            .find_one(doc! {"_id": self.coverage_hold_id(period.epoch)})
            .projection(doc! {"_id": 1})
            .max_time(IO_BUDGET)
            .session(&mut *session)
            .await
            .map_err(unavailable)?
            .is_some()
        {
            return Ok(false);
        }
        let projection = if self.contain_documents {
            doc! {"first_day":1,"closed_day":1,"admissions":1}
        } else {
            doc! {"first_day":1,"closed_day":1}
        };
        let row = records
            .find_one(filter)
            .projection(projection)
            .max_time(IO_BUDGET)
            .session(session)
            .await
            .map_err(unavailable)?;
        let Some(row) = row else { return Ok(false) };
        let first_day = row.get_i64("first_day").ok();
        let closed_day = integer_field(&row, "closed_day");
        if self.contain_documents {
            let Some((first_day, closed_day)) = first_day.zip(closed_day) else {
                return Ok(false);
            };
            if first_day < 0
                || closed_day < first_day
                || integer_field(&row, "admissions").is_none_or(|count| count < 0)
                || closed_day > self.database_day().await.map_err(unavailable)? - 2
            {
                return Ok(false);
            }
        }
        Ok(
            period.day >= first_day.ok_or(StatusCode::SERVICE_UNAVAILABLE)?
                && period.day <= closed_day.ok_or(StatusCode::SERVICE_UNAVAILABLE)?,
        )
    }
}

impl CreationOutcomes {
    pub(crate) fn spawn(
        self: std::sync::Arc<Self>,
        shutdown: tokio::sync::watch::Receiver<bool>,
    ) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            let mut failed_after = None;
            let mut tick = tokio::time::interval(Duration::from_secs(60));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tokio::select! {
                    biased;
                    _ = crate::shutdown::signalled(shutdown.clone()) => break,
                    _ = tick.tick() => {
                        let work = async {
                            if !matches!(tokio::time::timeout(Duration::from_secs(2), self.close_elapsed_days()).await, Ok(Ok(()))) {
                                tracing::warn!("Sandbox creation coverage closure did not complete");
                            }
                            if !matches!(tokio::time::timeout(Duration::from_secs(5), self.settle_expired_unlinked()).await, Ok(Ok(()))) {
                                tracing::warn!("Sandbox creation terminal settlement did not complete");
                            }
                            if !matches!(tokio::time::timeout(Duration::from_secs(5), self.settle_failed_linked(&mut failed_after)).await, Ok(Ok(()))) {
                                tracing::warn!("Sandbox creation failed-operation settlement did not complete");
                            }
                        };
                        tokio::select! {
                            biased;
                            _ = crate::shutdown::signalled(shutdown.clone()) => break,
                            () = work => {}
                        }
                    }
                }
            }
        })
    }
}
