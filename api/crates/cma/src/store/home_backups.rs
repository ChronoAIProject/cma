//! Majority-backed authority for independent home backup capture.
use super::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
use super::transaction_terminal::GuardedTerminal as _;
use cma_core_store::home_backups::{capture, codec, discovery, expiry};
use codec::{backup_document, read_backup, read_schedule, schedule_document};
#[cfg(test)]
use futures_util::TryStreamExt;
use layer2_core::sandbox::home_backup::*;
use layer2_core::sandbox::store::{Page, PageRequest};
use mongodb::{
    bson::{doc, Document},
    Client, ClientSession, Collection,
};
pub(crate) mod evidence_export;
pub(in crate::store) mod schema_v1;
#[cfg(test)]
mod tests;

pub const SCHEDULES_COLLECTION: &str = "home_backup_schedules";
pub const BACKUPS_COLLECTION: &str = "home_backups";

#[derive(Clone)]
pub(crate) struct MongoHomeBackupStore {
    client: Client,
    schedules: Collection<Document>,
    backups: Collection<Document>,
}
impl MongoHomeBackupStore {
    pub(crate) async fn open(
        client: &Client,
        database: &str,
    ) -> Result<Self, layer2_core::StoreError> {
        let db = client.database(database);
        schema_v1::require_prepared(&db).await?;
        Ok(Self {
            client: client.clone(),
            schedules: super::durability::majority_collection(&db, SCHEDULES_COLLECTION),
            backups: super::durability::majority_collection(&db, BACKUPS_COLLECTION),
        })
    }
}

#[async_trait::async_trait]
impl HomeBackupDiscoveryStore for MongoHomeBackupStore {
    // formal: no decision — Forward the page with the stored Sandboxes, the backups and the Sandbox reader.
    async fn backfill_schedules(
        &self,
        page: &PageRequest,
        now: &str,
    ) -> Result<Page<HomeBackupCoverage>, HomeBackupError> {
        let sandboxes = super::durability::majority_collection(
            &self.client.database(&self.schedules.namespace().db),
            "sandboxes",
        );
        let sources = discovery::DiscoverySources {
            sandboxes: &sandboxes,
            backups: &self.backups,
            read_sandbox: super::sandboxes::read_sandbox,
        };
        discovery::backfill_schedules(self, sources, page, now).await
    }
}

#[async_trait::async_trait]
impl HomeBackupRetirementStore for MongoHomeBackupStore {
    // formal: blocked — Forward the same schedule collection and seed to the retained retirement operation. | MongoDB driver | Core Store owns the retirement transaction. This function gives it the schedule collection and the unchanged seed. | store::home_backups::tests::retirement::retirement_fences_the_dispatched_holder_without_extending_its_drain_deadline
    async fn retire_schedule(
        &self,
        seed: &HomeBackupSchedule,
    ) -> Result<HomeBackupSchedule, HomeBackupError> {
        cma_core_store::home_backups::retirement::retire_schedule(&self.schedules, seed).await
    }
}

#[async_trait::async_trait]
impl HomeBackupStore for MongoHomeBackupStore {
    async fn get_schedule(&self, id: &str) -> Result<Option<HomeBackupSchedule>, HomeBackupError> {
        self.schedules
            .find_one(doc! {"_id":id})
            .await
            .map_err(failed)?
            .map(read_schedule)
            .transpose()
            .map_err(malformed)
    }
    async fn get_backup(&self, id: &str) -> Result<Option<HomeBackup>, HomeBackupError> {
        self.backups
            .find_one(doc! {"_id":id})
            .await
            .map_err(failed)?
            .map(read_backup)
            .transpose()
            .map_err(malformed)
    }
    async fn ensure_schedule(&self, value: &HomeBackupSchedule) -> Result<(), HomeBackupError> {
        if value.lease.is_some()
            || value.in_flight.is_some()
            || value.state != HomeBackupScheduleState::Active
            || value.revision != 1
            || value.next_fence != 1
        {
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
        if stored.home != value.home {
            return Err(HomeBackupError::Conflict);
        }
        Ok(())
    }
    async fn claim_due(
        &self,
        now: &str,
        holder: &str,
        until: &str,
    ) -> Result<Option<HomeBackupClaim>, HomeBackupError> {
        let Some(planned) = capture::plan_claim(&self.schedules, now, holder, until).await? else {
            return Ok(None);
        };
        let mut session = self.client.start_session().await.map_err(failed)?;
        start_transaction(&mut session).await.map_err(failed)?;
        let outcome = planned
            .publish(&self.schedules, &self.backups, &mut session)
            .await;
        finish(&mut session, outcome).await.map(Some)
    }
    async fn plan_capture(
        &self,
        claim: &HomeBackupClaim,
        backup: &HomeBackup,
        now: &str,
    ) -> Result<HomeBackupClaim, HomeBackupError> {
        let planned = capture::plan_capture(claim, backup)?;
        let mut session = self.client.start_session().await.map_err(failed)?;
        start_transaction(&mut session).await.map_err(failed)?;
        let outcome = planned
            .publish(&self.schedules, &self.backups, now, &mut session)
            .await;
        finish(&mut session, outcome).await
    }
    async fn save_capture(
        &self,
        claim: &HomeBackupClaim,
        schedule: &HomeBackupSchedule,
        backup: &HomeBackup,
        now: &str,
    ) -> Result<HomeBackupClaim, HomeBackupError> {
        let planned = capture::plan_step(claim, schedule, backup)?;
        let mut session = self.client.start_session().await.map_err(failed)?;
        start_transaction(&mut session).await.map_err(failed)?;
        let outcome = planned
            .publish(&self.schedules, &self.backups, now, &mut session)
            .await;
        finish(&mut session, outcome).await
    }
}

#[async_trait::async_trait]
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

    async fn claim_erasure(
        &self,
        backup_id: &str,
        now: &str,
        holder: &str,
        until: &str,
    ) -> Result<HomeBackup, HomeBackupError> {
        expiry::check_claim_times(now, until)?;
        let mut session = self.client.start_session().await.map_err(failed)?;
        start_transaction(&mut session).await.map_err(failed)?;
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

    async fn save_deletion(
        &self,
        claimed: &HomeBackup,
        observation: &HomeBackupDeletionObservation,
        now: &str,
    ) -> Result<HomeBackup, HomeBackupError> {
        let planned = expiry::plan_deletion(claimed, observation, now)?;
        let mut session = self.client.start_session().await.map_err(failed)?;
        start_transaction(&mut session).await.map_err(failed)?;
        let outcome = planned.publish(&self.backups, &mut session).await;
        finish(&mut session, outcome).await
    }
}

/// Commit an accepted step, or abort its transaction and keep the refusal.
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
    match commit_transaction(session).await {
        CommitOutcome::Committed => Ok(accepted),
        CommitOutcome::Retry(_) => Err(HomeBackupError::Conflict),
        CommitOutcome::Unknown(_) => Err(HomeBackupError::CommitUnknown),
        CommitOutcome::Failed(_) => Err(HomeBackupError::Unavailable),
    }
}

fn failed(error: mongodb::error::Error) -> HomeBackupError {
    if super::sandbox_mongo::is_transient(&error) {
        HomeBackupError::Conflict
    } else {
        HomeBackupError::Unavailable
    }
}
fn malformed(_: layer2_core::StoreError) -> HomeBackupError {
    HomeBackupError::Invalid("invalid stored home backup")
}
