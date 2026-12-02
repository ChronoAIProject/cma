//! Declare and provision the namespaces, indexes, and default settings used by CMA.
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Mutex,
    time::Duration,
};

use cma_service_auth::mongodb_authority::{verify_shared_schema, MongoAuthorityMode};
use cma_service_migrations::{atomic_lifecycle, Manifest, Release, Runner};
use futures_util::{future::BoxFuture, stream, StreamExt, TryStreamExt};
use mongodb::{
    bson::{doc, Document},
    options::ReadConcern,
    Client, Database, IndexModel,
};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::{migration_client, migration_database_name, verify_lifecycle_role_scope, Result};
use crate::store::sandbox_usage::interval_index;
use crate::{
    config::DefaultProfileConfig,
    store::{
        mongo::MongoStores, settings_defaults::InitialSettings, DefaultProfileSpec,
        MongoPlatformSettingsStore, MongoProfileStore,
    },
};

mod accounts;
mod deployment;
pub(crate) use accounts::verify_accounts;
use deployment::Preparation;
mod profiles;
use profiles::{profile_spec, profiles_present, uses_seeded_profiles};
mod receipt;
pub(crate) use receipt::verify;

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

    fn role(&self, db: &str, apply: bool) -> Document {
        let mut grants = vec![
            doc! {"resource":{"db":db,"collection":""},"actions":["listCollections"]},
            doc! {"resource":{"db":db,"collection":atomic_lifecycle::LEDGER},
            "actions":if apply {vec!["find","insert","update","createCollection"]} else {vec!["find"]}},
        ];
        for collection in &self.collections {
            let mut actions = vec!["listIndexes"];
            if apply {
                actions.push("createCollection");
                if self.indexes.contains_key(collection) {
                    actions.push("createIndex");
                }
            }
            if collection == SETTINGS || PROFILE_SEEDS.iter().any(|(name, _)| *name == collection) {
                actions.push("find");
                if apply {
                    actions.extend(["insert", "update"]);
                }
            }
            deployment::migration_actions(collection, &mut actions, apply);
            grants.push(doc! {"resource":{"db":db,"collection":collection},"actions":actions});
        }
        doc! {"createRole":"cma_am_startup_schema_migrator","privileges":grants,"roles":[]}
    }

    async fn inspect(
        &self,
        db: &Database,
        replicas: bool,
        creation_outcomes: bool,
    ) -> Result<bool> {
        let existing: BTreeSet<_> = db
            .list_collection_names()
            .filter(doc! {"type":"collection"})
            .await
            .map_err(startup_io)?
            .into_iter()
            .collect();
        let required = |collection: &str| {
            (replicas || !super::super::isolation::replicas::COLLECTIONS.contains(&collection))
                && (creation_outcomes || collection != super::super::creation_outcomes::COLLECTION)
        };
        if !self
            .collections
            .iter()
            .filter(|name| required(name))
            .all(|name| existing.contains(name))
        {
            return Ok(false);
        }
        let checks: Vec<BoxFuture<'static, Result<()>>> = self
            .indexes
            .iter()
            .filter(|(collection, _)| required(collection))
            .map(|(collection, models)| {
                let database = db.clone();
                let collection = collection.clone();
                let models = models.clone();
                let check: BoxFuture<'static, Result<()>> = Box::pin(async move {
                    cma_service_migrations::indexes(&database, &collection, models)
                        .await
                        .map_err(startup_io)
                });
                check
            })
            .collect();
        let indexes = cma_service_migrations::inspect(async {
            stream::iter(checks)
                .buffer_unordered(12)
                .try_collect::<Vec<_>>()
                .await?;
            Ok(())
        })
        .await?;
        Ok(indexes
            && interval_index::inspect(db)
                .await
                .map_err(|_| "usage interval index verification failed")?
            && settings_present(db).await?)
    }

    async fn apply(&self, db: &Database, preparation: &Preparation) -> Result<()> {
        let existing: BTreeSet<_> = db
            .list_collection_names()
            .filter(doc! {"type":"collection"})
            .await
            .map_err(startup_io)?
            .into_iter()
            .collect();
        for collection in self.collections.difference(&existing) {
            cma_service_migrations::command(db, doc! {"create": collection})
                .await
                .map_err(startup_io)?;
        }
        for (collection, indexes) in &self.indexes {
            cma_service_migrations::indexes(db, collection, indexes.clone())
                .await
                .map_err(startup_io)?;
        }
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

pub(super) async fn execute(arguments: &[String]) -> Result<Value> {
    let name = migration_database_name()?;
    let print = arguments
        .first()
        .is_some_and(|arg| arg == "--print-migration-role");
    let client = if print {
        Client::with_uri_str("mongodb://127.0.0.1")
            .await
            .map_err(|_| "database configuration")?
    } else {
        migration_client(&name).await?
    };
    let db = client.database(&name);
    let plan = Plan::load(&db).await?;
    let manifest = plan.manifest()?;
    let operator = || cma_service_migrations::operator_role(&name, atomic_lifecycle::LEDGER);
    if print {
        let role = match arguments {
            [_, _] => plan.role(&name, true),
            [_, _, option] if option == "--operator" => operator(),
            _ => return Err("invalid startup schema role invocation"),
        };
        return serde_json::to_value(role).map_err(|_| "role encoding");
    }
    let mode = MongoAuthorityMode::from_env("CHRONO_MONGODB_AUTHORITY_MODE")?;
    let status = db
        .run_command(doc! {"connectionStatus":1,"showPrivileges":true})
        .await
        .map_err(|_| "database authority unavailable")?;
    let writer = || plan.role(&name, true);
    let (required, permitted) = match arguments.first().map(String::as_str) {
        Some("--migration-plan") => (plan.role(&name, false), writer()),
        Some("--migration-status") => (plan.role(&name, false), writer()),
        Some("--migration-reconcile") => (operator(), operator()),
        _ => (writer(), writer()),
    };
    verify_shared_schema(&status, &name, &required)
        .map_err(|_| "migration database authority is insufficient")?;
    if mode == MongoAuthorityMode::Isolated {
        verify_lifecycle_role_scope(&status, &permitted)?;
    }
    let runner = runner(&db, manifest).await?;
    let preparation = || {
        let mut lookup = crate::config::migration_lookup()
            .map_err(|_| "invalid feature switch configuration")?;
        Preparation::from_lookup(&mut lookup).map_err(|_| "invalid startup migration configuration")
    };
    match arguments {
        [command, _] if command == "--migration-plan" => {
            let configuration = preparation()?;
            let ready = schema_prepared(&db, &plan, &configuration).await?
                && configuration.inspect(&db).await?;
            runner.plan(manifest, ready).await
        }
        [command, _] if command == "--migration-status" => {
            let mut status = runner.status(manifest).await?;
            let idle = status["active"].is_null()
                && status["pending_effect"].is_null()
                && status["latest_attempt"]["outcome"] != "running";
            let inspection = async {
                let configuration = preparation()?;
                Ok::<_, &'static str>(
                    schema_prepared(&db, &plan, &configuration).await?
                        && configuration.inspect(&db).await?,
                )
            };
            let prepared = if status["completed"] == true && idle {
                match inspection.await {
                    Ok(prepared) => prepared,
                    Err(reason) => {
                        status["deployment_error"] = Value::String(reason.into());
                        false
                    }
                }
            } else {
                false
            };
            status["deployment_prepared"] = Value::Bool(prepared);
            Ok(status)
        }
        [command, _, checksum, image] if command == "--migration-apply" => {
            apply_plan(
                &db,
                &runner,
                &plan,
                &preparation()?,
                Release {
                    source: option_env!("CHRONO_BUILD_SHA").unwrap_or(""),
                    image,
                },
                checksum,
            )
            .await
        }
        [command, _, attempt, fence, effect, evidence] if command == "--migration-reconcile" => {
            runner
                .reconcile(
                    manifest,
                    attempt,
                    fence.parse().map_err(|_| "invalid fence")?,
                    effect,
                    evidence,
                )
                .await?;
            Ok(serde_json::json!({"migration":ID,"outcome":"reconciled"}))
        }
        _ => Err("invalid startup schema migration invocation"),
    }
}

async fn apply_plan(
    db: &Database,
    runner: &Runner,
    plan: &Plan,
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
                || preparation.inspect(db),
                || preparation.apply(db),
            )
            .await;
    }
    runner
        .apply(
            manifest,
            checksum,
            release,
            || async {
                Ok(
                    schema_prepared(db, plan, preparation).await?
                        && preparation.inspect(db).await?,
                )
            },
            || async {
                plan.apply(db, preparation).await?;
                preparation.apply(db).await
            },
        )
        .await
}

#[cfg(test)]
pub(crate) async fn fixture_role(db: &Database) -> Result<Document> {
    Ok(Plan::load(db).await?.role(db.name(), true))
}

#[cfg(test)]
pub(crate) async fn fixture_checksum(db: &Database) -> Result<String> {
    Ok(Plan::load(db).await?.manifest()?.checksum())
}
#[cfg(test)]
pub(crate) async fn provision_fixture(db: &Database, native: bool) -> Result<()> {
    let plan = Plan::load(db).await?;
    let manifest = plan.manifest()?;
    let runner = runner(db, manifest).await?;
    let image = format!("fixture/cma-agent-manager@sha256:{}", "a".repeat(64));
    let preparation = Preparation::from_lookup(&mut |key| {
        Ok(match key {
            "CHRONO_SANDBOX_PROVIDER" if native => Some("agent-sandbox".into()),
            "CHRONO_DEPLOYMENT_ID" => Some("fixture".into()),
            _ => None,
        })
    })
    .map_err(|_| "fixture startup migration configuration")?;
    apply_plan(
        db,
        &runner,
        &plan,
        &preparation,
        Release {
            source: &"a".repeat(40),
            image: &image,
        },
        &manifest.checksum(),
    )
    .await?;
    Ok(())
}
