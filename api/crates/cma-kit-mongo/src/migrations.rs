//! Majority-durable attempts, atomically admitted with a renewable server-time lease.
use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, DateTime, Document, Timestamp},
    options::{ReadConcern, ReturnDocument},
    Client, ClientSession, Collection, Database,
};
use serde_json::{json, Value};
use std::{future::Future, marker::PhantomData, time::Duration};

use crate::transactions::CommitResolution;

type Result<T> = std::result::Result<T, &'static str>;
const LOCK: &str = "runner";
const LEASE_MS: i64 = 30_000;

mod abort;
mod completion;
pub(crate) mod rules;
pub use rules::{checksum_matches, next_fence_matches};

// formal: core — Read the catalog's ordered IDs and return the selected entry. | migrations::rules::migration_position
pub fn find_step<S: MigrationStep>(id: &str) -> Option<S> {
    let ids: Vec<_> = S::STEPS.iter().copied().map(S::id).collect();
    rules::migration_position(&ids, id).map(|index| S::STEPS[index])
}

// formal: blocked — Format the caller's literal migration ID as its manifest key through the format library. | migration_contract::registry_and_history_match_exact_material
pub fn manifest_id(id: &str) -> String {
    format!("manifest:{id}")
}

// formal: blocked — Encode the ordered manifest, attempt, barrier and lease cases as a MongoDB filter. | migration_contract::registry_and_history_match_exact_material
pub fn unsupported_history_filter<S: MigrationStep>() -> Document {
    let allowed: Vec<_> = S::STEPS.iter().copied().flat_map(|step| [
        doc! {"kind":"manifest","_id":manifest_id(step.id()),"migration":step.id(),"checksum":step.checksum()},
        doc! {"kind":"attempt","migration":step.id(),"checksum":step.checksum()},
        doc! {"kind":"index_abort","_id":"destructive_ddl","migration":step.id(),"checksum":step.checksum()},
    ]).chain([doc! {"kind":"lease","_id":LOCK}]).collect();
    doc! {"$or":[
        {"schema":{"$ne":1_i64}}, {"schema":{"$not":{"$type":["int","long"]}}},
        {"schema":{"$type":"array"}}, {"kind":{"$not":{"$type":"string"}}},
        {"kind":{"$type":"array"}}, {"$nor":allowed}
    ]}
}

/// A service's migration catalog and transaction boundary.
pub trait MigrationStep: Copy + Send + Sync + 'static {
    const COLLECTION: &'static str;
    const STEPS: &'static [Self];
    const IO: Duration;

    fn id(self) -> &'static str;
    fn checksum(self) -> String;
    fn max_changes(self) -> i64;
    fn effect_field(self) -> &'static str;
    fn validate_identity(source: &str, image: &str) -> Result<()>;
    fn start_transaction(
        session: &mut ClientSession,
    ) -> impl Future<Output = mongodb::error::Result<()>> + Send;
    fn commit_transaction(
        session: &mut ClientSession,
    ) -> impl Future<Output = CommitResolution<mongodb::error::Error>> + Send;
}

pub struct Identity<S> {
    source: String,
    image: String,
    step: PhantomData<S>,
}

impl<S: MigrationStep> Identity<S> {
    // formal: blocked — Validate the release identity at the service boundary and retain its original strings. | migration_contract::registry_and_history_match_exact_material
    pub fn new(source: &str, image: &str) -> Result<Self> {
        S::validate_identity(source, image)?;
        Ok(Self {
            source: source.into(),
            image: image.into(),
            step: PhantomData,
        })
    }
}

pub struct Lease {
    pub attempt: String,
    pub fence: i64,
}

pub struct Ledger<S> {
    client: Client,
    database: Database,
    rows: Collection<Document>,
    pub step: S,
}

impl<S: MigrationStep> Ledger<S> {
    // formal: blocked — Construct a majority-durable collection for the caller and retain its step and handles. | migration_contract::renewal_requires_one_owned_row_with_an_unexpired_lease
    pub fn for_step(client: Client, database: Database, step: S) -> Self {
        Self {
            rows: crate::majority_collection(&database, S::COLLECTION),
            client,
            database,
            step,
        }
    }

    // formal: blocked — Read supported history then manifests, lease and barrier in the recorded order. | migration_contract::bootstrap_accepts_only_the_namespace_exists_command_error
    pub async fn preflight(&self) -> Result<()> {
        if self
            .rows
            .find_one(unsupported_history_filter::<S>())
            .max_time(S::IO)
            .await
            .map_err(|_| "migration ledger unavailable")?
            .is_some()
        {
            return Err("unknown migration history; older migrator refused");
        }
        for &step in S::STEPS {
            if let Some(row) = self
                .rows
                .find_one(doc! {"_id":manifest_id(step.id())})
                .max_time(S::IO)
                .await
                .map_err(|_| "migration manifest unavailable")?
            {
                manifest_completed(&row, step.id(), &step.checksum())?;
            }
        }
        if let Some(row) = self
            .rows
            .find_one(doc! {"_id":LOCK})
            .max_time(S::IO)
            .await
            .map_err(|_| "migration lease unavailable")?
        {
            validate_lock(&row)?;
        }
        self.abort_barrier(None).await?;
        Ok(())
    }

    // formal: blocked — Verify the inventory before bootstrap and reconcile each write by reading its original key on error. | migration_contract::bootstrap_accepts_only_the_namespace_exists_command_error
    pub async fn initialize(&self) -> Result<()> {
        self.preflight().await?;
        // An explicit CLI bootstrap only. Never replace existing validators.
        if let Err(error) = self.database.create_collection(S::COLLECTION).await {
            let command_code = match error.kind.as_ref() {
                mongodb::error::ErrorKind::Command(command) => Some(command.code),
                _ => None,
            };
            if !rules::existing_namespace(command_code) {
                return Err("migration ledger bootstrap unavailable");
            }
        }
        let manifest = doc! {"_id":manifest_id(self.step.id()),"schema":1_i64,"kind":"manifest",
        "migration":self.step.id(),"checksum":self.step.checksum(),"completed":false};
        if self.rows.insert_one(manifest).await.is_err() {
            let row = self
                .rows
                .find_one(doc! {"_id":manifest_id(self.step.id())})
                .max_time(S::IO)
                .await
                .map_err(|_| "manifest insertion outcome uncertain")?
                .ok_or("manifest insertion outcome uncertain")?;
            manifest_completed(&row, self.step.id(), &self.step.checksum())?;
        }
        let lock = doc! {"_id":LOCK,"schema":1_i64,"kind":"lease","fence":0_i64,
        "holder":"","expires_at":DateTime::from_millis(0),"acquired_at":DateTime::from_millis(0)};
        if self.rows.insert_one(lock).await.is_err() {
            let row = self
                .rows
                .find_one(doc! {"_id":LOCK})
                .max_time(S::IO)
                .await
                .map_err(|_| "lease insertion outcome uncertain")?
                .ok_or("lease insertion outcome uncertain")?;
            validate_lock(&row)?;
        }
        Ok(())
    }

    // formal: blocked — Read the durable receipt only for a qualified completed manifest. | migration_contract::manifest_requires_the_right_receipt_at_the_right_phase
    pub async fn completed(&self) -> Result<bool> {
        let row = self
            .rows
            .find_one(doc! {"_id":manifest_id(self.step.id())})
            .max_time(S::IO)
            .await
            .map_err(|_| "migration completion unavailable")?;
        let Some(row) = row else {
            return Ok(false);
        };
        if !manifest_completed(&row, self.step.id(), &self.step.checksum())? {
            return Ok(false);
        }
        let receipt = row
            .get_str("completion_attempt")
            .map_err(|_| "completion receipt missing")?;
        if self
            .rows
            .find_one(doc! {"_id":receipt,"schema":1_i64,"kind":"attempt",
            "migration":self.step.id(),"checksum":self.step.checksum(),"outcome":"completed"})
            .max_time(S::IO)
            .await
            .map_err(|_| "completion receipt unavailable")?
            .is_none()
        {
            return Err("completion receipt missing");
        }
        Ok(true)
    }

    // formal: blocked — Claim at the transaction boundary without destructive recovery. | migration_contract::claim_checks_history_barrier_and_manifest_before_writes
    pub async fn claim(&self, identity: &Identity<S>) -> Result<Lease> {
        self.claim_inner(identity, None).await
    }

    // formal: blocked — Read the barrier and manifest before taking the lease and writing an attempt in one transaction. | migration_contract::claim_checks_history_barrier_and_manifest_before_writes
    async fn claim_inner(&self, identity: &Identity<S>, abort_fence: Option<i64>) -> Result<Lease> {
        let attempt = format!("attempt:{}", uuid::Uuid::new_v4().simple());
        let mut session = self
            .client
            .start_session()
            .await
            .map_err(|_| "migration session unavailable")?;
        S::start_transaction(&mut session)
            .await
            .map_err(|_| "migration transaction unavailable")?;
        if self
            .rows
            .find_one(unsupported_history_filter::<S>())
            .max_time(S::IO)
            .session(&mut session)
            .await
            .map_err(|_| "migration history unavailable")?
            .is_some()
        {
            return Err("unknown migration history; older migrator refused");
        }
        if self
            .abort_barrier(Some(&mut session))
            .await?
            .is_some_and(|row| row.get_str("state").ok() != Some("settled"))
        {
            return Err(abort::UNSETTLED);
        }
        let manifest = self
            .rows
            .find_one(doc! {"_id":manifest_id(self.step.id())})
            .session(&mut session)
            .await
            .map_err(|_| "migration manifest unavailable")?
            .ok_or("migration manifest missing")?;
        if manifest_completed(&manifest, self.step.id(), &self.step.checksum())? {
            return Err("migration completed concurrently; verify status");
        }
        let lock = self
            .rows
            .find_one_and_update(
                doc! {"_id":LOCK,"schema":1_i64,"kind":"lease","fence":{"$lt":i64::MAX},
                "$expr":{"$lte":["$expires_at","$$NOW"]}},
                vec![doc! {"$set":{"holder":&attempt,"acquired_at":"$$NOW",
                "expires_at":{"$add":["$$NOW",LEASE_MS]},"fence":{"$add":["$fence",1_i64]}}}],
            )
            .return_document(ReturnDocument::After)
            .session(&mut session)
            .await
            .map_err(|_| "migration lease claim unavailable")?
            .ok_or("migration executor is busy")?;
        validate_lock(&lock)?;
        let fence = lock
            .get_i64("fence")
            .map_err(|_| "migration fence malformed")?;
        let started_at = *lock
            .get_datetime("acquired_at")
            .map_err(|_| "migration timestamp malformed")?;
        let row = doc! {"_id":&attempt,"schema":1_i64,"kind":"attempt",
        "migration":self.step.id(),"checksum":self.step.checksum(),
        "source":&identity.source,"image":&identity.image,"fence":fence,
        "started_at":started_at,"outcome":"running"};
        self.rows
            .insert_one(row.clone())
            .session(&mut session)
            .await
            .map_err(|_| "migration attempt unavailable")?;
        let lease = Lease {
            attempt: attempt.clone(),
            fence,
        };
        if let Some(previous_fence) = abort_fence {
            if !rules::next_fence_matches(previous_fence, fence) {
                return Err("abort predecessor changed; reconcile before retry");
            }
            self.register_abort(&lease, &mut session).await?;
        }
        match S::commit_transaction(&mut session).await {
            CommitResolution::Committed => (),
            CommitResolution::Unknown(_) => {
                // Read the committed snapshot, not a potentially older majority view.
                let retained = self
                    .read_at(session.operation_time(), doc! {"_id":&attempt})
                    .await?;
                if retained.as_ref() != Some(&row) {
                    return Err("migration admission commit unknown; inspect status");
                }
            }
            _ => return Err("migration admission transaction failed"),
        }
        Ok(lease)
    }

    // formal: blocked — Build the MongoDB predicate for the exact holder and fence with a live server-time expiry. | migration_contract::renewal_requires_one_owned_row_with_an_unexpired_lease
    fn owned(lease: &Lease) -> Document {
        doc! {"_id":LOCK,"schema":1_i64,"kind":"lease","holder":&lease.attempt,"fence":lease.fence,
        "$expr":{"$gt":["$expires_at","$$NOW"]}}
    }

    // formal: blocked — Renew with the original holder and fence predicate and require one matching update. | migration_contract::renewal_requires_one_owned_row_with_an_unexpired_lease
    pub async fn renew(&self, lease: &Lease) -> Result<()> {
        let result = self
            .rows
            .update_one(
                Self::owned(lease),
                vec![doc! {"$set":{"expires_at":{"$add":["$$NOW",LEASE_MS]}}}],
            )
            .await
            .map_err(|_| "migration lease renewal unavailable")?;
        rules::require_one_match(result.matched_count, "migration lease lost")
    }

    // formal: blocked — Read reconciliation evidence at the supplied snapshot time through the driver. | migration_contract::status_refuses_invalid_completion_counts
    async fn read_at(&self, time: Option<Timestamp>, query: Document) -> Result<Option<Document>> {
        let time = time.ok_or("migration commit has no reconciliation time")?;
        let mut snapshot = self
            .client
            .start_session()
            .snapshot(true)
            .snapshot_time(time)
            .await
            .map_err(|_| "migration commit snapshot unavailable")?;
        self.rows
            .find_one(query)
            .read_concern(ReadConcern::snapshot())
            .max_time(S::IO)
            .session(&mut snapshot)
            .await
            .map_err(|_| "migration commit reconciliation unavailable")
    }

    // formal: blocked — Read ordered attempts and their durable completion evidence through the driver. | migration_contract::status_refuses_invalid_completion_counts
    pub async fn status(&self) -> Result<Value> {
        let rows: Vec<_> = self
            .rows
            .find(doc! {"kind":"attempt", "migration":self.step.id()})
            .sort(doc! {"started_at":-1,"fence":-1})
            .limit(20)
            .max_time(S::IO)
            .await
            .map_err(|_| "migration status unavailable")?
            .try_collect()
            .await
            .map_err(|_| "migration status unavailable")?;
        let mut attempts = Vec::new();
        for row in rows {
            let outcome = row
                .get_str("outcome")
                .map_err(|_| "migration outcome malformed")?;
            if !["running", "completed", "failed"].contains(&outcome) {
                return Err("migration outcome unknown");
            }
            let source = row
                .get_str("source")
                .map_err(|_| "migration source missing")?;
            let image = row
                .get_str("image")
                .map_err(|_| "migration image missing")?;
            S::validate_identity(source, image)?;
            let changed = row.get_i64("changed").ok();
            if !rules::effect_count_valid(outcome == "completed", changed, self.step.max_changes())
            {
                return Err("migration effect count malformed");
            }
            attempts.push(json!({"fence":row.get_i64("fence").map_err(|_| "migration fence malformed")?,
                "outcome":outcome,"source":source,"image":image,(self.step.effect_field()):changed,
                "started_at":row.get_datetime("started_at")
                    .map_err(|_| "migration start malformed")?.timestamp_millis(),
                "finished_at":row.get_datetime("finished_at").ok().map(|time|time.timestamp_millis())}));
        }
        Ok(
            json!({"migration":self.step.id(),"checksum":self.step.checksum(),
            "completed":self.completed().await?,"recent_attempts":attempts,
            "history_limit":20,"running_means":"unfinished; takeover requires lease expiry and no unsettled destructive DDL",
            "destructive_ddl":self.abort_barrier(None).await?.map(|row| json!({
                "migration":row.get_str("migration").unwrap(), "fence":row.get_i64("fence").unwrap(),
                "state":row.get_str("state").unwrap(),
                "recovery_required":row.get_str("state").unwrap() != "settled",
            }))}),
        )
    }
}

// formal: core — Qualify BSON manifest identity and project the completion fields without changing refusal order. | migrations::rules::completion_state
pub fn manifest_completed(row: &Document, migration: &str, checksum: &str) -> Result<bool> {
    if row.get_i64("schema").ok() != Some(1)
        || row.get_str("kind").ok() != Some("manifest")
        || row.get_str("migration").ok() != Some(migration)
        || !row
            .get_str("checksum")
            .is_ok_and(|value| checksum_matches(value, checksum))
        || row.keys().any(|key| {
            ![
                "_id",
                "schema",
                "kind",
                "migration",
                "checksum",
                "completed",
                "completion_attempt",
            ]
            .contains(&key.as_str())
        })
    {
        return Err("migration manifest checksum or shape drift");
    }
    let receipt = match row.get("completion_attempt") {
        None => rules::Receipt::Missing,
        Some(mongodb::bson::Bson::String(_)) => rules::Receipt::Text,
        Some(_) => rules::Receipt::Invalid,
    };
    rules::completion_state(row.get_bool("completed").ok(), receipt)
}

// formal: blocked — Decode the BSON lease fields and require the original stored field set. | migration_contract::claim_checks_history_barrier_and_manifest_before_writes
fn validate_lock(row: &Document) -> Result<()> {
    if row.get_i64("schema").ok() != Some(1)
        || row.get_str("kind").ok() != Some("lease")
        || row.get_i64("fence").map_or(true, |value| value < 0)
        || row.get_str("holder").is_err()
        || row.get_datetime("expires_at").is_err()
        || row.get_datetime("acquired_at").is_err()
        || row.keys().any(|key| {
            ![
                "_id",
                "schema",
                "kind",
                "fence",
                "holder",
                "expires_at",
                "acquired_at",
            ]
            .contains(&key.as_str())
        })
    {
        return Err("migration lease malformed");
    }
    Ok(())
}
