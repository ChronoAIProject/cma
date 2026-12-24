//! Declare and provision the namespaces, indexes, and default settings used by CMA.
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Mutex,
    time::Duration,
};

use cma_service_auth::mongodb_authority::{verify_shared_schema, MongoAuthorityMode};
use cma_service_migrations::{atomic_lifecycle, Manifest, Release, Runner};
use mongodb::{
    bson::{doc, Document},
    options::ReadConcern,
    Client, Database, IndexModel,
};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::{
    lifecycle_history, migration_client, migration_database_name, verify_lifecycle_role_scope,
    Result,
};
use crate::store::sandbox_usage::interval_index;
use crate::{
    config::DefaultProfileConfig,
    store::{
        mongo::MongoStores, settings_defaults::InitialSettings, DefaultProfileSpec,
        MongoPlatformSettingsStore, MongoProfileStore,
    },
};

mod accounts;
mod catalog;
mod deployment;
pub(crate) use accounts::verify_accounts;
use deployment::Preparation;
mod profiles;
use profiles::{profile_spec, profiles_present, uses_seeded_profiles};
mod receipt;
pub(crate) use receipt::verify;
mod serving_schema;

mod to_cma_agent_manager;
pub(super) use to_cma_agent_manager::execute;

pub(crate) const ID: &str = "agent-manager-startup-schema-v1";
const DESCRIPTION: &str =
    "provision Agent Manager store collections, exact indexes and platform settings";
const SETTINGS: &str = "platform_settings";
const PROFILE_SEEDS: &[(&str, &str)] = &[
    ("agent_profiles", layer2_core::DEFAULT_AGENT_PROFILE_ID),
    (
        "agent_profile_revisions",
        layer2_core::DEFAULT_AGENT_PROFILE_ID,
    ),
    (
        "workspace_profiles",
        layer2_core::DEFAULT_WORKSPACE_PROFILE_ID,
    ),
    (
        "workspace_profile_revisions",
        layer2_core::DEFAULT_WORKSPACE_PROFILE_ID,
    ),
    ("sandbox_profiles", layer2_core::DEFAULT_SANDBOX_PROFILE_ID),
    (
        "sandbox_profile_revisions",
        layer2_core::DEFAULT_SANDBOX_PROFILE_ID,
    ),
];
const IO: Duration = Duration::from_secs(2);

tokio::task_local! {
    static DECLARATION: Mutex<Plan>;
}

#[derive(Default)]
pub(super) struct Plan {
    collections: BTreeSet<String>,
    indexes: BTreeMap<String, Vec<IndexModel>>,
}

pub(in crate::store) fn record_collections(collections: &[&str]) -> bool {
    DECLARATION
        .try_with(|plan| {
            plan.lock()
                .unwrap()
                .collections
                .extend(collections.iter().map(ToString::to_string));
        })
        .is_ok()
}

pub(in crate::store) fn record_indexes(collection: &str, indexes: &[IndexModel]) -> bool {
    DECLARATION
        .try_with(|plan| {
            let mut plan = plan.lock().unwrap();
            plan.collections.insert(collection.to_owned());
            plan.indexes
                .entry(collection.to_owned())
                .or_default()
                .extend_from_slice(indexes);
        })
        .is_ok()
}

impl Plan {
    pub(super) async fn load(db: &Database) -> Result<Self> {
        DECLARATION
            .scope(Mutex::new(Self::default()), async {
                Box::pin(MongoStores::declare_schema(db))
                    .await
                    .map_err(|error| {
                        tracing::error!(%error, "Agent Manager startup schema declaration failed");
                        "Agent Manager startup schema declaration failed"
                    })?;
                Ok(DECLARATION.with(|plan| std::mem::take(&mut *plan.lock().unwrap())))
            })
            .await
    }

    pub(super) fn manifest(&self) -> Result<Manifest> {
        let mut digest = Sha256::new();
        for collection in &self.collections {
            let descriptor = doc! {
                "collection": collection,
                "indexes": mongodb::bson::serialize_to_bson(
                    self.indexes.get(collection).map_or(&[][..], Vec::as_slice),
                ).map_err(|_| "startup schema index encoding")?,
            };
            let bytes = mongodb::bson::serialize_to_vec(&descriptor)
                .map_err(|_| "startup schema descriptor encoding")?;
            digest.update((bytes.len() as u64).to_be_bytes());
            digest.update(bytes);
        }
        digest.update(
            mongodb::bson::serialize_to_vec(&interval_index::definition())
                .map_err(|_| "usage interval index encoding")?,
        );
        Ok(Manifest {
            id: ID,
            prerequisites: &[atomic_lifecycle::MIGRATION_ID],
            definition: DESCRIPTION,
            schema_fingerprint: digest.finalize().into(),
        })
    }

    async fn inspect(
        &self,
        db: &Database,
        replicas: bool,
        creation_outcomes: bool,
    ) -> Result<bool> {
        let required = |collection: &str| {
            (replicas || !super::super::isolation::replicas::COLLECTIONS.contains(&collection))
                && (creation_outcomes || collection != super::super::creation_outcomes::COLLECTION)
        };
        Ok(self.catalog_present(db, required).await?
            && interval_index::inspect(db)
                .await
                .map_err(|_| "usage interval index verification failed")?
            && settings_present(db).await?)
    }

    async fn apply(&self, db: &Database, preparation: &Preparation) -> Result<()> {
        self.apply_catalog(db, |_| true).await?;
        interval_index::ensure(db)
            .await
            .map_err(|_| "usage interval index migration failed")?;
        let settings = mongodb::bson::serialize_to_bson(&preparation.settings.platform())
            .map_err(|_| "default platform settings encoding")?;
        cma_service_migrations::update(
            db, SETTINGS, doc! {"_id":"platform"},
            doc! {"$setOnInsert":{"document_schema_version":1_i64,"revision":0_i64,"settings":settings}},
            true, false,
        ).await.map_err(startup_io)?;
        if uses_seeded_profiles(db).await? {
            let policy = crate::profile_policy::profile_route_policy();
            profiles::store(db, preparation.containment)
                .seed_default_profiles(
                    &profile_spec(&preparation.profiles),
                    policy.capacity_bounds,
                    policy.public_value_scanner.as_ref(),
                )
                .await
                .map_err(|error| {
                    tracing::error!(%error, "Agent Manager default profile seed failed");
                    "default profile seed failed"
                })?;
        }
        Ok(())
    }
}

fn startup_io(error: mongodb::error::Error) -> &'static str {
    crate::startup::Dependency::observe_bounded_startup_io(&error, false);
    tracing::warn!(%error, "Agent Manager startup schema verification failed");
    "Agent Manager startup schema verification failed"
}

async fn settings_present(db: &Database) -> Result<bool> {
    let row = db
        .collection::<Document>(SETTINGS)
        .find_one(doc! {"_id":"platform"})
        .projection(doc! {"_id":1})
        .read_concern(ReadConcern::majority())
        .max_time(IO)
        .await
        .map_err(startup_io)?;
    Ok(row.is_some())
}

async fn schema_prepared(db: &Database, plan: &Plan, preparation: &Preparation) -> Result<bool> {
    if !plan.inspect(db, true, true).await? || !profiles_present(db).await? {
        return Ok(false);
    }
    if uses_seeded_profiles(db).await? {
        let policy = crate::profile_policy::profile_route_policy();
        profiles::store(db, preparation.containment)
            .verify_seeded_profiles(
                &profile_spec(&preparation.profiles),
                policy.capacity_bounds,
                policy.public_value_scanner.as_ref(),
            )
            .await
            .map_err(|_| "existing default profiles do not match deployment configuration")?;
    }
    Ok(true)
}

pub(super) async fn lifecycle_runner(db: &Database) -> Result<Runner> {
    runner(db, Plan::load(db).await?.manifest()?).await
}

async fn runner(db: &Database, manifest: Manifest) -> Result<Runner> {
    atomic_lifecycle::runner_with(db, &[manifest]).await
}

async fn apply_plan(
    db: &Database,
    runner: &Runner,
    plan: &Plan,
    extra: &Plan,
    preparation: &Preparation,
    release: Release<'_>,
    checksum: &str,
) -> Result<Value> {
    let manifest = plan.manifest()?;
    if runner.completed(manifest).await? {
        if !schema_prepared(db, plan, preparation).await? {
            return Err("completed startup schema has drifted");
        }
        return runner
            .prepare_after_completion(
                manifest,
                checksum,
                release,
                || preparation.inspect(db, extra),
                || preparation.apply(db, extra),
            )
            .await;
    }
    let inspect = || async {
        Ok(schema_prepared(db, plan, preparation).await? && preparation.inspect(db, extra).await?)
    };
    let apply = || async {
        plan.apply(db, preparation).await?;
        preparation.apply(db, extra).await
    };
    // Fixture setup uses the test harness stack. Keep the sizeable migration
    // futures out of the test instantiation of Runner's generic state.
    #[cfg(test)]
    let (inspect, apply) = (|| Box::pin(inspect()), || Box::pin(apply()));
    runner
        .apply(manifest, checksum, release, inspect, apply)
        .await
}

#[cfg(test)]
pub(crate) async fn fixture_role(db: &Database) -> Result<Document> {
    let extra = serving_schema::load(db).await?;
    Ok(Plan::load(db).await?.role(&extra, db.name(), true))
}

#[cfg(test)]
pub(crate) async fn fixture_checksum(db: &Database) -> Result<String> {
    Ok(Plan::load(db).await?.manifest()?.checksum())
}
#[cfg(test)]
pub(crate) async fn provision_fixture(db: &Database, native: bool) -> Result<()> {
    apply_fixture(db, native, false).await.map(|_| ())
}

#[cfg(test)]
pub(crate) async fn apply_fixture(db: &Database, native: bool, predecessor: bool) -> Result<Value> {
    let plan = Plan::load(db).await?;
    let manifest = plan.manifest()?;
    let runner = runner(db, manifest).await?;
    let image = format!("fixture/cma-agent-manager@sha256:{}", "a".repeat(64));
    let preparation = Preparation::from_lookup(&mut |key| {
        Ok(match key {
            "CHRONO_SANDBOX_PROVIDER" if native => Some("agent-sandbox".into()),
            "CHRONO_WARM_POOL_V2_ENABLED" => Some("true".into()),
            "CHRONO_DEPLOYMENT_ID" => Some("fixture".into()),
            _ => None,
        })
    })
    .map_err(|_| "fixture startup migration configuration")?;
    let mut extra = serving_schema::load(db).await?;
    if predecessor {
        serving_schema::omit_member_claim_for_predecessor(&mut extra);
    }
    apply_plan(
        db,
        &runner,
        &plan,
        &extra,
        &preparation,
        Release {
            source: &"a".repeat(40),
            image: &image,
        },
        &manifest.checksum(),
    )
    .await
}
