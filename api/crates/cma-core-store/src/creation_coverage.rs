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
    admission_window, closed_day, compare_operator, confirmed_coverage, coverage_health,
    coverage_lookup, coverage_may_start, coverage_start_raced, coverage_writable, Certificate,
    ClosedDay, ConfirmedCoverage, CoverageLookup, DayTerm, HealthStep, CLOSING_DELAY_DAYS, DAY_MS,
};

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

// formal: blocked — Write the current UTC day of the server's own clock. | MongoDB BSON | No choice here. The server divides its clock by one day and rounds down, as creation_coverage::rules::utc_day does. | creation_coverage::every_term_of_the_day_window_keeps_its_query_text
#[doc(hidden)]
pub fn current_day() -> Document {
    doc! {"$toLong": {"$floor": {"$divide": [{"$toLong": "$$NOW"}, DAY_MS]}}}
}

// formal: core — Read a whole number stored in either BSON width. | BSON Document | Each accessor returns a value only for its own integer width. | creation_coverage::rules::stored_whole_number
fn integer_field(row: &Document, field: &str) -> Option<i64> {
    let value = row.get(field);
    rules::stored_whole_number(value.and_then(Bson::as_i64), value.and_then(Bson::as_i32))
}

// formal: blocked — Read the four checked fields of a certificate row. | BSON Document | A missing field and a field of another type are both absent. Decided by creation_coverage::rules::coverage_health and creation_coverage::rules::closed_day from these facts. | creation_coverage::a_certificate_row_keeps_only_whole_numbers_and_the_current_version
#[doc(hidden)]
pub fn certificate(row: &Document) -> Certificate {
    Certificate {
        first_day: row.get_i64("first_day").ok(),
        closed_day: integer_field(row, "closed_day"),
        admissions: integer_field(row, "admissions"),
        current_version: cma_kit_mongo::require_version(row, VERSION).is_ok(),
    }
}

// formal: blocked — Write one term of the day window in the query language of the database. | MongoDB BSON | No choice here. The terms come from creation_coverage::rules::admission_window. | creation_coverage::every_term_of_the_day_window_keeps_its_query_text
#[doc(hidden)]
pub fn day_term(term: DayTerm) -> Bson {
    match term {
        DayTerm::Day(day) => day.into(),
        DayTerm::FirstDay => "$first_day".into(),
        DayTerm::ClosedDay => "$closed_day".into(),
        DayTerm::Today => current_day().into(),
    }
}

impl CreationCoverage<'_> {
    // formal: blocked — Address the certificate of an epoch. | String formatting | No choice here. Both values are written as given. | creation_coverage::a_certificate_and_its_hold_keep_their_stored_names
    #[doc(hidden)]
    pub fn coverage_id(&self, epoch: &str) -> String {
        format!("coverage:{}:{epoch}", self.deployment)
    }

    // formal: blocked — Address the hold of an epoch. | String formatting | No choice here. Both values are written as given. | creation_coverage::a_certificate_and_its_hold_keep_their_stored_names
    #[doc(hidden)]
    pub fn coverage_hold_id(&self, epoch: &str) -> String {
        format!("coverage-hold:{}:{epoch}", self.deployment)
    }

    // formal: blocked — Address the configured certificate with its version and first day. | BSON Document | No choice here. | creation_coverage::a_certificate_and_its_hold_keep_their_stored_names
    #[doc(hidden)]
    pub fn coverage_filter(&self) -> Document {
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

    // formal: blocked — Record the hold of the configured epoch beside its certificate. | MongoDB driver | No choice here. The upsert only inserts, so a stored hold stays as it is. | creation_coverage::a_lost_server_is_reported_by_every_read_and_write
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

    // formal: blocked — Send one described insert through the migration fence. | MongoDB driver and migration fence | No choice here. The fence and the driver report their own errors. | creation_coverage::a_lost_server_is_reported_by_every_read_and_write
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

    // formal: core — Read the UTC day from the clock of the database server. | MongoDB | An answer without a clock is refused. | creation_coverage::rules::utc_day
    async fn database_day(&self) -> Result<i64, StoreError> {
        let clock = self
            .database
            .run_command(doc! {"hello":1, "maxTimeMS":750})
            .await
            .map_err(self.driver_error)?;
        let now = clock
            .get_datetime("localTime")
            .map_err(|_| StoreError::Malformed("database clock unavailable".into()))?;
        Ok(rules::utc_day(now.timestamp_millis()))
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

    // formal: core — Answer whether a certificate durably closed this day, in the caller's snapshot. | MongoDB | A held configured epoch is refused by creation_coverage::rules::coverage_lookup before the first read. | creation_coverage::rules::closed_day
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
        let hold = records
            .find_one(doc! {"_id": self.coverage_hold_id(epoch)})
            .projection(doc! {"_id": 1})
            .max_time(self.io_budget)
            .session(&mut *session)
            .await
            .map_err(self.driver_error)?;
        let contained = self.contain_documents;
        let mut found = None;
        let mut answer = closed_day(hold.is_some(), contained, day, found, None);
        if answer == ClosedDay::ReadCertificate {
            let projection = if contained {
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
            found = Some(row.as_ref().map(certificate));
            answer = closed_day(false, contained, day, found, None);
        }
        if answer == ClosedDay::AskClock {
            let today = self.database_day().await?;
            answer = closed_day(false, contained, day, found, Some(today));
        }
        match answer {
            ClosedDay::Closed => Ok(true),
            ClosedDay::Open => Ok(false),
            ClosedDay::Unreadable | ClosedDay::ReadCertificate | ClosedDay::AskClock => Err(
                StoreError::Malformed("creation coverage certificate is unreadable".into()),
            ),
        }
    }
}

// formal: blocked — Read the server's code of a refused single write and of no other error. | MongoDB driver error | Decided by creation_coverage::rules::coverage_start_raced from this code. | creation_coverage::only_a_refused_single_write_has_a_code
#[doc(hidden)]
pub fn write_error_code(error: &mongodb::error::Error) -> Option<i32> {
    match error.kind.as_ref() {
        mongodb::error::ErrorKind::Write(mongodb::error::WriteFailure::WriteError(write)) => {
            Some(write.code)
        }
        _ => None,
    }
}
