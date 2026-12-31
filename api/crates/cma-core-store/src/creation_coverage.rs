//! The daily certificate that proves which past days hold no unrecorded Sandbox creation.

use std::time::Duration;

use layer2_core::StoreError;
use mongodb::{
    bson::{doc, Bson, DateTime, Document},
    options::ReturnDocument,
    ClientSession, Collection, Database,
};

use crate::creation_startup::{CoverageHealth, COLLECTION};
use crate::DOCUMENT_SCHEMA_VERSION as VERSION;

pub mod rules;
use rules::{
    admission_window, closed_day, confirmed_coverage, coverage_health, coverage_lookup,
    coverage_may_start, coverage_start_raced, coverage_writable, Certificate, ClosedDay, Compare,
    ConfirmedCoverage, CoverageLookup, DayTerm, HealthStep, CLOSING_DELAY_DAYS,
};

const DAY_MS: i64 = 86_400_000;

/// The certificate of one deployment and epoch, with the flags that were read at startup.
pub struct CreationCoverage<'a> {
    pub database: &'a Database,
    pub records: &'a Collection<Document>,
    pub deployment: &'a str,
    pub epoch: &'a str,
    pub first_day: i64,
    pub held: bool,
    pub contain_documents: bool,
    pub io_budget: Duration,
    pub driver_error: fn(mongodb::error::Error) -> StoreError,
    pub damaged_row: fn(&str, Option<&Bson>),
}

// formal: no decision — Name the current UTC day in the clock of the database server.
fn current_day() -> Document {
    doc! {"$toLong": {"$floor": {"$divide": [{"$toLong": "$$NOW"}, DAY_MS]}}}
}

// formal: core — Read a whole number stored in either BSON width. | BSON Document | The two integer widths hold the same number. | creation_coverage::rules::stored_whole_number
fn integer_field(row: &Document, field: &str) -> Option<i64> {
    match row.get(field) {
        Some(Bson::Int64(value)) => rules::stored_whole_number(Some(*value), None),
        Some(Bson::Int32(value)) => rules::stored_whole_number(None, Some(*value)),
        _ => rules::stored_whole_number(None, None),
    }
}

// formal: no decision — Read the four checked fields of a certificate row.
fn certificate(row: &Document) -> Certificate {
    Certificate {
        first_day: row.get_i64("first_day").ok(),
        closed_day: integer_field(row, "closed_day"),
        admissions: integer_field(row, "admissions"),
        current_version: cma_kit_mongo::require_version(row, VERSION).is_ok(),
    }
}

// formal: no decision — Write one term of the day window in the query language of the database.
fn day_term(term: DayTerm) -> Bson {
    match term {
        DayTerm::Day(day) => day.into(),
        DayTerm::FirstDay => "$first_day".into(),
        DayTerm::ClosedDay => "$closed_day".into(),
        DayTerm::Today => current_day().into(),
    }
}

// formal: no decision — Write one comparison in the query language of the database.
fn compare_operator(compare: Compare) -> &'static str {
    match compare {
        Compare::AtLeast => "$gte",
        Compare::Above => "$gt",
        Compare::AtMost => "$lte",
    }
}

impl CreationCoverage<'_> {
    // formal: no decision — Address the certificate of an epoch.
    fn coverage_id(&self, epoch: &str) -> String {
        format!("coverage:{}:{epoch}", self.deployment)
    }

    // formal: no decision — Address the hold of an epoch.
    fn coverage_hold_id(&self, epoch: &str) -> String {
        format!("coverage-hold:{}:{epoch}", self.deployment)
    }

    // formal: no decision — Address the configured certificate with its version and first day.
    fn coverage_filter(&self) -> Document {
        doc! {"_id": self.coverage_id(self.epoch), "document_schema_version": VERSION, "first_day": self.first_day}
    }

    // formal: core — Create a missing certificate only for the next UTC day, and read it again when another process created it first. | creation_coverage::rules::coverage_may_start
    pub async fn initialize(&self) -> Result<bool, StoreError> {
        if let Some(healthy) = self.confirm().await? {
            return Ok(healthy);
        }
        // Initialization cannot certify a past day after data loss or restore.
        if !coverage_may_start(self.first_day, self.database_day().await?) {
            return Err(StoreError::Malformed(
                "creation coverage must start on the next UTC day".into(),
            ));
        }
        let filter = self.coverage_filter();
        let update = doc! {"$setOnInsert": {
            "document_schema_version": VERSION, "first_day": self.first_day,
            "closed_day": self.first_day - 1, "admissions": 0_i64,
        }};
        let result = self.upsert("prepareCreationCoverage", filter, update).await;
        if coverage_start_raced(
            self.contain_documents,
            result.as_ref().err().and_then(write_error_code),
        ) {
            if let Some(healthy) = self.confirm().await? {
                return Ok(healthy);
            }
        }
        result.map_err(self.driver_error)?;
        Ok(true)
    }

    // formal: core — Report an existing certificate, and hold a damaged one before answering. | creation_coverage::rules::confirmed_coverage
    async fn confirm(&self) -> Result<Option<bool>, StoreError> {
        match confirmed_coverage(self.read_health().await?) {
            ConfirmedCoverage::Absent => Ok(None),
            ConfirmedCoverage::Usable => Ok(Some(true)),
            ConfirmedCoverage::Held => Ok(Some(false)),
            ConfirmedCoverage::HoldFirst => {
                self.persist_hold().await?;
                Ok(Some(false))
            }
        }
    }

    // formal: no decision — Record the hold of the configured epoch beside its certificate.
    pub async fn persist_hold(&self) -> Result<(), StoreError> {
        // The original certificate remains in place. A successor must still
        // refuse it if a previously future day has since elapsed.
        self.upsert(
            "holdCreationCoverage",
            doc! {"_id": self.coverage_hold_id(self.epoch)},
            doc! {"$setOnInsert": {"document_schema_version": VERSION}},
        )
        .await
        .map_err(self.driver_error)?;
        Ok(())
    }

    // formal: no decision — Send one described insert through the migration fence.
    async fn upsert(
        &self,
        operation: &str,
        filter: Document,
        update: Document,
    ) -> mongodb::error::Result<()> {
        let descriptor =
            doc! {(operation):{"collection":COLLECTION,"filter":&filter,"update":&update}};
        cma_service_migrations::effect(self.database, descriptor, async {
            self.records
                .update_one(filter, update)
                .upsert(true)
                .await
                .map(|_| ())
        })
        .await
    }

    // formal: core — Read the hold before the certificate, and ask the clock only for a certificate that closed a day. | creation_coverage::rules::coverage_health
    pub async fn read_health(&self) -> Result<CoverageHealth, StoreError> {
        let hold_id = self.coverage_hold_id(self.epoch);
        let hold = self
            .records
            .find_one(doc! {"_id": &hold_id})
            .projection(doc! {"_id": 1})
            .max_time(self.io_budget)
            .await
            .map_err(self.driver_error)?;
        if let HealthStep::Known(health) = coverage_health(
            hold.is_some(),
            self.contain_documents,
            None,
            self.first_day,
            None,
        ) {
            return Ok(health);
        }
        let filter = if self.contain_documents {
            doc! {"_id": self.coverage_id(self.epoch)}
        } else {
            self.coverage_filter()
        };
        let row = self
            .records
            .find_one(filter)
            .max_time(self.io_budget)
            .await
            .map_err(self.driver_error)?;
        let found = Some(row.as_ref().map(certificate));
        let mut step = coverage_health(false, self.contain_documents, found, self.first_day, None);
        if matches!(step, HealthStep::AskClock) {
            let today = self.database_day().await?;
            step = coverage_health(
                false,
                self.contain_documents,
                found,
                self.first_day,
                Some(today),
            );
        }
        let health = match step {
            HealthStep::Known(health) => health,
            HealthStep::ReadCertificate | HealthStep::AskClock => CoverageHealth::Invalid,
        };
        if let (CoverageHealth::Invalid, Some(row)) = (health, &row) {
            (self.damaged_row)(COLLECTION, row.get("_id"));
        }
        Ok(health)
    }

    // formal: no decision — Read the UTC day from the clock of the database server.
    async fn database_day(&self) -> Result<i64, StoreError> {
        let clock = self
            .database
            .run_command(doc! {"hello":1, "maxTimeMS":750})
            .await
            .map_err(self.driver_error)?;
        let now = clock
            .get_datetime("localTime")
            .map_err(|_| StoreError::Malformed("database clock unavailable".into()))?;
        Ok(now.timestamp_millis().div_euclid(DAY_MS))
    }

    // formal: core — Close every day up to the closing delay, unless the certificate is held. | creation_coverage::rules::coverage_writable
    pub async fn close_elapsed_days(&self) -> Result<(), StoreError> {
        if !coverage_writable(self.held) {
            return Ok(());
        }
        let mut filter = self.coverage_filter();
        let last_closed = doc! {"$subtract": [current_day(), CLOSING_DELAY_DAYS]};
        filter.insert("$expr", doc! {"$lt": ["$closed_day", last_closed.clone()]});
        self.records
            .update_one(filter, vec![doc! {"$set": {"closed_day": last_closed}}])
            .await
            .map_err(self.driver_error)?;
        Ok(())
    }

    // formal: core — Count one admission on an open day inside the caller's transaction. | MongoDB | The server compares the planned window with its own clock. | creation_coverage::rules::admission_window
    pub async fn admit_day(
        &self,
        day: i64,
        session: &mut ClientSession,
    ) -> Result<Option<DateTime>, mongodb::error::Error> {
        if !coverage_writable(self.held) {
            return Ok(None);
        }
        let mut filter = self.coverage_filter();
        let window = admission_window(day).map(|check| {
            doc! {(compare_operator(check.compare)): [day_term(check.left), day_term(check.right)]}
        });
        filter.insert("$expr", doc! {"$and": window.to_vec()});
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
            .max_time(self.io_budget)
            .session(session)
            .await?;
        Ok(row.and_then(|row| row.get_datetime("admission_clock").ok().copied()))
    }

    // formal: core — Answer whether a certificate durably closed this day, in the caller's snapshot. | creation_coverage::rules::closed_day
    pub async fn is_closed(
        &self,
        records: &Collection<Document>,
        epoch: &str,
        day: i64,
        session: &mut ClientSession,
    ) -> Result<bool, StoreError> {
        let filter = match coverage_lookup(self.held, epoch, self.epoch) {
            CoverageLookup::Refuse => return Ok(false),
            CoverageLookup::Configured => self.coverage_filter(),
            // A retired epoch's certificate can prove absence only for days
            // that were durably closed while that epoch was configured.
            CoverageLookup::Retired => {
                doc! {"_id":self.coverage_id(epoch), "document_schema_version":VERSION}
            }
        };
        // A hold remains authoritative across flag changes and epoch rotation.
        if records
            .find_one(doc! {"_id": self.coverage_hold_id(epoch)})
            .projection(doc! {"_id": 1})
            .max_time(self.io_budget)
            .session(&mut *session)
            .await
            .map_err(self.driver_error)?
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
            .max_time(self.io_budget)
            .session(session)
            .await
            .map_err(self.driver_error)?;
        let Some(row) = row else { return Ok(false) };
        let certificate = certificate(&row);
        let mut answer = closed_day(self.contain_documents, day, certificate, None);
        if answer == ClosedDay::AskClock {
            let today = self.database_day().await?;
            answer = closed_day(self.contain_documents, day, certificate, Some(today));
        }
        match answer {
            ClosedDay::Closed => Ok(true),
            ClosedDay::Open => Ok(false),
            ClosedDay::Unreadable | ClosedDay::AskClock => Err(StoreError::Malformed(
                "creation coverage certificate is unreadable".into(),
            )),
        }
    }
}

// formal: no decision — Read the server's code of a refused single write.
fn write_error_code(error: &mongodb::error::Error) -> Option<i32> {
    match error.kind.as_ref() {
        mongodb::error::ErrorKind::Write(mongodb::error::WriteFailure::WriteError(write)) => {
            Some(write.code)
        }
        _ => None,
    }
}
