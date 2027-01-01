//! The Home Backup store over its schedules and backups.

use async_trait::async_trait;
use cma_kit_mongo::majority_collection;
use layer2_core::sandbox::{
    home_backup::{
        HomeBackup, HomeBackupClaim, HomeBackupCoverage, HomeBackupDeletionObservation,
        HomeBackupDeletionStore, HomeBackupDiscoveryStore, HomeBackupError,
        HomeBackupRetirementStore, HomeBackupSchedule, HomeBackupStore,
    },
    store::{Page, PageRequest},
};
use mongodb::{
    bson::{doc, Document},
    Client, ClientSession, Collection, Database,
};

use super::{
    capture,
    codec::{read_backup, read_schedule, schedule_document},
    discovery::{self, SandboxReader},
    expiry, failed, malformed,
    retirement::{retire_schedule, retirement_home},
    retirement_rules::home_backup_retirement_home_matches,
    store_rules::{home_backup_commit_error, home_backup_schedule_starts},
};
use crate::transaction_terminal::{
    publication::{commit_transaction, start_transaction},
    GuardedTerminal as _,
};

pub const SCHEDULES_COLLECTION: &str = "home_backup_schedules";
pub const BACKUPS_COLLECTION: &str = "home_backups";

#[derive(Clone)]
pub struct MongoHomeBackupStore {
    client: Client,
    sandboxes: Collection<Document>,
    pub schedules: Collection<Document>,
    pub backups: Collection<Document>,
    read_sandbox: SandboxReader,
}

impl MongoHomeBackupStore {
    // formal: no decision — Bind the three collections with majority reads and writes. The caller has checked the schema.
    pub fn new(database: &Database, read_sandbox: SandboxReader) -> Self {
        Self {
            client: database.client().clone(),
            sandboxes: majority_collection(database, "sandboxes"),
            schedules: majority_collection(database, SCHEDULES_COLLECTION),
            backups: majority_collection(database, BACKUPS_COLLECTION),
            read_sandbox,
        }
    }

    // formal: blocked — Open one transaction on a new session. | Awaited MongoDB driver | Only a driver error returns early; failed names it by home_backup_store_failure. | store::home_backups::tests::capture::dual_holder_claims_and_catalog_publication_are_transactionally_fenced
    async fn transaction(&self) -> Result<ClientSession, HomeBackupError> {
        let mut session = self.client.start_session().await.map_err(failed)?;
        start_transaction(&mut session).await.map_err(failed)?;
        Ok(session)
    }
}

#[async_trait]
impl HomeBackupDiscoveryStore for MongoHomeBackupStore {
    // formal: no decision — Forward the page with the stored Sandboxes, the backups and the Sandbox reader.
    async fn backfill_schedules(
        &self,
        page: &PageRequest,
        now: &str,
    ) -> Result<Page<HomeBackupCoverage>, HomeBackupError> {
        let sources = discovery::DiscoverySources {
            sandboxes: &self.sandboxes,
            backups: &self.backups,
            read_sandbox: self.read_sandbox,
        };
        discovery::backfill_schedules(self, sources, page, now).await
    }
}

#[async_trait]
impl HomeBackupRetirementStore for MongoHomeBackupStore {
    // formal: no decision — Forward the seed to the retirement of the stored schedules.
    async fn retire_schedule(
        &self,
        seed: &HomeBackupSchedule,
    ) -> Result<HomeBackupSchedule, HomeBackupError> {
        retire_schedule(&self.schedules, seed).await
    }
}

#[async_trait]
impl HomeBackupStore for MongoHomeBackupStore {
    // formal: blocked — Read one schedule by its identity. | Awaited MongoDB driver and record codec | Only a driver error returns early; an unreadable row is invalid. | store::home_backups::tests::schema_tests::explicit_readers_preserve_retained_records_and_refuse_unknown_shapes
    async fn get_schedule(&self, id: &str) -> Result<Option<HomeBackupSchedule>, HomeBackupError> {
        self.schedules
            .find_one(doc! {"_id":id})
            .await
            .map_err(failed)?
            .map(read_schedule)
            .transpose()
            .map_err(malformed)
    }

    // formal: blocked — Read one backup by its identity. | Awaited MongoDB driver and record codec | Only a driver error returns early; an unreadable row is invalid. | store::home_backups::tests::schema_tests::explicit_readers_preserve_retained_records_and_refuse_unknown_shapes
    async fn get_backup(&self, id: &str) -> Result<Option<HomeBackup>, HomeBackupError> {
        self.backups
            .find_one(doc! {"_id":id})
            .await
            .map_err(failed)?
            .map(read_backup)
            .transpose()
            .map_err(malformed)
    }

    // formal: core — Store a new schedule once and accept a stored one only for the same Home. | MongoDB driver | The upsert keeps an existing row, so the stored row is read again. Also decided by home_backup_retirement_home_matches. | home_backups::store_rules::home_backup_schedule_starts
    async fn ensure_schedule(&self, value: &HomeBackupSchedule) -> Result<(), HomeBackupError> {
        if !home_backup_schedule_starts(
            value.state,
            value.revision,
            value.next_fence,
            value.lease.is_some(),
            value.in_flight.is_some(),
        ) {
            return Err(HomeBackupError::Conflict);
        }
        let row = schedule_document(value).map_err(malformed)?;
        self.schedules
            .update_one(doc! {"_id":&value.id}, doc! {"$setOnInsert":row})
            .upsert(true)
            .await
            .map_err(failed)?;
        let stored = self
            .get_schedule(&value.id)
            .await?
            .ok_or(HomeBackupError::Conflict)?;
        if home_backup_retirement_home_matches(
            retirement_home(&stored.home),
            retirement_home(&value.home),
        ) {
            Ok(())
        } else {
            Err(HomeBackupError::Conflict)
        }
    }

    // formal: blocked — Plan the claim of a due schedule, then write it in one transaction. | Awaited MongoDB driver | capture::plan_claim decides; without a due schedule no transaction starts, and finish names the end. | store::home_backups::tests::capture::dual_holder_claims_and_catalog_publication_are_transactionally_fenced
    async fn claim_due(
        &self,
        now: &str,
        holder: &str,
        until: &str,
    ) -> Result<Option<HomeBackupClaim>, HomeBackupError> {
        let Some(planned) = capture::plan_claim(&self.schedules, now, holder, until).await? else {
            return Ok(None);
        };
        let mut session = self.transaction().await?;
        let outcome = planned
            .publish(&self.schedules, &self.backups, &mut session)
            .await;
        finish(&mut session, outcome).await.map(Some)
    }

    // formal: blocked — Check a new capture, then write it in one transaction. | Awaited MongoDB driver | capture::plan_capture decides before the transaction starts, and finish names the end. | store::home_backups::tests::capture::expired_and_stolen_document_leases_cannot_publish_or_insert_catalog_rows
    async fn plan_capture(
        &self,
        claim: &HomeBackupClaim,
        backup: &HomeBackup,
        now: &str,
    ) -> Result<HomeBackupClaim, HomeBackupError> {
        let planned = capture::plan_capture(claim, backup)?;
        let mut session = self.transaction().await?;
        let outcome = planned
            .publish(&self.schedules, &self.backups, now, &mut session)
            .await;
        finish(&mut session, outcome).await
    }

    // formal: blocked — Check a capture step, then write it in one transaction. | Awaited MongoDB driver | capture::plan_step decides before the transaction starts, and finish names the end. | store::home_backups::tests::capture::capture_rejects_illegal_transitions_and_immutable_intent_changes_and_closes_failed
    async fn save_capture(
        &self,
        claim: &HomeBackupClaim,
        schedule: &HomeBackupSchedule,
        backup: &HomeBackup,
        now: &str,
    ) -> Result<HomeBackupClaim, HomeBackupError> {
        let planned = capture::plan_step(claim, schedule, backup)?;
        let mut session = self.transaction().await?;
        let outcome = planned
            .publish(&self.schedules, &self.backups, now, &mut session)
            .await;
        finish(&mut session, outcome).await
    }
}

#[async_trait]
impl HomeBackupDeletionStore for MongoHomeBackupStore {
    // formal: no decision — Forward the expiry claim to the stored backups.
    async fn claim_expiry(
        &self,
        now: &str,
        holder: &str,
        until: &str,
    ) -> Result<Option<HomeBackup>, HomeBackupError> {
        expiry::claim_expiry(&self.backups, now, holder, until).await
    }

    // formal: no decision — Forward the claim of an expiring backup to the stored backups.
    async fn claim_expiring(
        &self,
        now: &str,
        holder: &str,
        until: &str,
    ) -> Result<Option<HomeBackup>, HomeBackupError> {
        expiry::claim_expiring(&self.backups, now, holder, until).await
    }

    // formal: blocked — Check the times of the claim, then claim the erasure in one transaction. | Awaited MongoDB driver | expiry::check_claim_times and expiry::claim_erasure decide, and finish names the end. | store::home_backups::tests::expiry::erasure_requires_a_fenced_quiescent_erasing_schedule_and_never_overrides_pins
    async fn claim_erasure(
        &self,
        backup_id: &str,
        now: &str,
        holder: &str,
        until: &str,
    ) -> Result<HomeBackup, HomeBackupError> {
        expiry::check_claim_times(now, until)?;
        let mut session = self.transaction().await?;
        let outcome = expiry::claim_erasure(
            &self.backups,
            &self.schedules,
            backup_id,
            now,
            holder,
            until,
            &mut session,
        )
        .await;
        finish(&mut session, outcome).await
    }

    // formal: blocked — Check a deletion step, then write it in one transaction. | Awaited MongoDB driver | expiry::plan_deletion decides before the transaction starts, and finish names the end. | store::home_backups::tests::expiry::deletion_requires_absence_and_rejects_stale_fences_before_publishing_receipt
    async fn save_deletion(
        &self,
        claimed: &HomeBackup,
        observation: &HomeBackupDeletionObservation,
        now: &str,
    ) -> Result<HomeBackup, HomeBackupError> {
        let planned = expiry::plan_deletion(claimed, observation, now)?;
        let mut session = self.transaction().await?;
        let outcome = planned.publish(&self.backups, &mut session).await;
        finish(&mut session, outcome).await
    }
}

/// Commit an accepted step, or abort its transaction and keep the refusal.
// formal: core — Abort a refused step, commit an accepted one and name the result of the commit. | MongoDB driver | The refusal of a step is never replaced by an abort error. | home_backups::store_rules::home_backup_commit_error
async fn finish<T>(
    session: &mut ClientSession,
    outcome: Result<T, HomeBackupError>,
) -> Result<T, HomeBackupError> {
    let accepted = match outcome {
        Ok(accepted) => accepted,
        Err(error) => {
            // Dropping a session also aborts. Await explicit cleanup when possible;
            // never turn a failed transaction into successful publication.
            let _ = session.abort_guarded().await;
            return Err(error);
        }
    };
    let committed = commit_transaction(session).await;
    match home_backup_commit_error(&committed) {
        None => Ok(accepted),
        Some(error) => Err(error),
    }
}
