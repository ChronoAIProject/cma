//! Cutover prerequisites whose identities come from the current deployment.
use mongodb::Database;

use crate::{
    config::{
        deployment_id_from_lookup, migration_flag, CreationOutcomesConfig, DefaultProfileConfig,
        DocumentStorageConfig,
    },
    store::{
        creation_outcomes::CreationOutcomes, runtime_routing::MongoRuntimeRouting,
        settings_defaults::InitialSettings, MongoRegistrationCapacityStore,
    },
};

use super::Result;

pub(super) struct Preparation {
    pub(super) settings: InitialSettings,
    pub(super) profiles: DefaultProfileConfig,
    native: Option<String>,
    admissions: bool,
    coverage: Option<CreationOutcomesConfig>,
    pub(super) containment: bool,
    reclamation: Option<String>,
}

impl Preparation {
    pub(super) fn from_lookup(
        lookup: &mut impl FnMut(&str) -> std::result::Result<Option<String>, String>,
    ) -> std::result::Result<Self, String> {
        let native = match lookup("CHRONO_SANDBOX_PROVIDER")?.as_deref() {
            Some("agent-sandbox") => Some(deployment_id_from_lookup(lookup)?),
            None | Some("opensandbox" | "none") => None,
            Some(_) => return Err("invalid Sandbox provider".into()),
        };
        let reclaim = migration_flag(lookup, "CHRONO_DOCUMENT_RECLAIM_ENABLED")?;
        let delete = migration_flag(lookup, "CHRONO_DOCUMENT_OBJECT_DELETION_ENABLED")?;
        let reclamation = if reclaim && delete {
            let storage = DocumentStorageConfig::from_lookup(lookup)?
                .ok_or("document reclamation requires storage maintenance")?;
            Some(crate::document_storage::namespace_sha256(&storage)?)
        } else {
            None
        };
        Ok(Self {
            settings: InitialSettings::new(migration_flag(
                lookup,
                "CHRONO_VISITOR_TWO_SANDBOX_DEFAULTS_ENABLED",
            )?),
            profiles: DefaultProfileConfig::from_lookup(lookup)?,
            native,
            admissions: migration_flag(lookup, "CHRONO_ADMISSION_CEILINGS_WRITES_ENABLED")?,
            coverage: CreationOutcomesConfig::from_lookup(lookup)?,
            containment: migration_flag(lookup, "CHRONO_STARTUP_DOCUMENT_CONTAINMENT_ENABLED")?,
            reclamation,
        })
    }

    pub(super) async fn inspect(&self, db: &Database) -> Result<bool> {
        if let Some(deployment) = &self.native {
            if !MongoRuntimeRouting::cutover_prepared(db, deployment)
                .await
                .map_err(|_| "runtime routing migration not prepared")?
            {
                return Ok(false);
            }
        }
        if self.admissions
            && !MongoRegistrationCapacityStore::activation_prepared(db)
                .await
                .map_err(|_| "registration activation observation failed")?
        {
            return Ok(false);
        }
        if let Some(config) = &self.coverage {
            if !CreationOutcomes::coverage_prepared(db, config.clone(), self.containment)
                .await
                .map_err(|_| "creation coverage observation failed")?
            {
                return Ok(false);
            }
        }
        if let Some(namespace) = &self.reclamation {
            if !crate::document_artifacts::MongoDocumentStore::new(db.clone())
                .reclamation_prepared(namespace.clone())
                .await
                .map_err(|_| "document reclamation observation failed")?
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub(super) async fn apply(&self, db: &Database) -> Result<()> {
        if let Some(deployment) = &self.native {
            MongoRuntimeRouting::prepare_native_cutover(db, deployment)
                .await
                .map_err(|error| {
                    tracing::warn!(%error, "native cutover preparation failed");
                    "startup migration prerequisite failed"
                })?;
        }
        if self.admissions {
            effect(db, mongodb::bson::doc! {"prepareRegistrationCapacity":{"collection":"sandbox_admissions","id":{"scope":"registration_capacity"}}}, async {
                MongoRegistrationCapacityStore::prepare_activation(db, self.settings).await
            })
            .await?;
        }
        if let Some(config) = &self.coverage {
            CreationOutcomes::prepare_coverage(db, config.clone(), self.containment)
                .await
                .map_err(|error| {
                    tracing::warn!(%error, "creation coverage preparation failed");
                    "startup migration prerequisite failed"
                })?;
        }
        if let Some(namespace) = &self.reclamation {
            effect(db, mongodb::bson::doc! {"prepareDocumentReclamation":{"collection":crate::document_artifacts::QUOTA_COLLECTION,"namespace_sha256":namespace}}, async {
                crate::document_artifacts::MongoDocumentStore::new(db.clone())
                    .prepare_reclamation(namespace.clone())
                    .await
            })
            .await?;
        }
        Ok(())
    }
}

async fn effect<E: std::fmt::Display>(
    db: &Database,
    command: mongodb::bson::Document,
    work: impl std::future::Future<Output = std::result::Result<(), E>>,
) -> Result<()> {
    cma_service_migrations::effect(db, command, async {
        work.await
            .map_err(|error| mongodb::error::Error::custom(error.to_string()))
    })
    .await
    .map_err(|error| {
        tracing::warn!(%error, "startup migration prerequisite failed");
        "startup migration prerequisite failed"
    })
}

pub(super) fn migration_actions(collection: &str, actions: &mut Vec<&str>, apply: bool) {
    match collection {
        "runtime_backend_routes" | "sandbox_admissions" | "sandbox_creation_proofs" => {
            actions.push("find");
            if apply {
                actions.extend(["insert", "update"]);
            }
        }
        "sandboxes" | crate::document_artifacts::QUOTA_COLLECTION if apply => {
            actions.extend(["find", "update"]);
        }
        crate::document_artifacts::QUOTA_COLLECTION => actions.push("find"),
        _ => (),
    }
}
