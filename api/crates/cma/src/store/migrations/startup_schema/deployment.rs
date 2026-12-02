//! Cutover prerequisites whose identities come from the current deployment.
use mongodb::Database;

use crate::{
    config::{deployment_id_from_lookup, CreationOutcomesConfig, DocumentStorageConfig},
    store::{
        creation_outcomes::CreationOutcomes, runtime_routing::MongoRuntimeRouting,
        settings_defaults::InitialSettings, MongoRegistrationCapacityStore,
    },
};

use super::Result;

pub(super) fn migration_actions(collection: &str, actions: &mut Vec<&str>) {
    match collection {
        "runtime_backend_routes" | "sandbox_admissions" | "sandbox_creation_proofs" => {
            actions.extend(["find", "insert", "update"]);
        }
        "sandboxes" | crate::document_artifacts::QUOTA_COLLECTION => {
            actions.extend(["find", "update"])
        }
        _ => (),
    }
}

pub(super) async fn prepare(db: &Database, settings: InitialSettings) -> Result<()> {
    let mut lookup = |key: &str| match std::env::var(key) {
        Ok(value) => Ok(Some(value)),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(error) => Err(error.to_string()),
    };
    if std::env::var("CHRONO_SANDBOX_PROVIDER").as_deref() == Ok("agent-sandbox") {
        let deployment = deployment_id_from_lookup(&mut lookup)
            .map_err(|_| "invalid runtime routing deployment")?;
        MongoRuntimeRouting::prepare_native_cutover(db, &deployment)
            .await
            .map_err(|error| {
                tracing::warn!(%error, "runtime routing migration refused");
                "runtime routing migration refused"
            })?;
    }
    if std::env::var("CHRONO_ADMISSION_CEILINGS_WRITES_ENABLED").as_deref() == Ok("true") {
        MongoRegistrationCapacityStore::prepare_activation(db, settings)
            .await
            .map_err(|error| {
                tracing::warn!(%error, "registration capacity activation refused");
                "registration capacity activation refused"
            })?;
    }
    if let Some(config) = CreationOutcomesConfig::from_lookup(&mut lookup)
        .map_err(|_| "invalid creation outcome configuration")?
    {
        let containment =
            std::env::var("CHRONO_STARTUP_DOCUMENT_CONTAINMENT_ENABLED").as_deref() == Ok("true");
        CreationOutcomes::prepare_coverage(db, config, containment)
            .await
            .map_err(|error| {
                tracing::warn!(%error, "creation coverage activation refused");
                "creation coverage activation refused"
            })?;
    }
    if std::env::var("CHRONO_DOCUMENT_RECLAIM_ENABLED").as_deref() == Ok("true")
        && std::env::var("CHRONO_DOCUMENT_OBJECT_DELETION_ENABLED").as_deref() == Ok("true")
    {
        let storage = DocumentStorageConfig::from_lookup(&mut lookup)
            .map_err(|_| "invalid document storage configuration")?
            .ok_or("document reclamation requires storage maintenance")?;
        let namespace = crate::document_storage::namespace_sha256(&storage)
            .map_err(|_| "invalid document storage namespace")?;
        crate::document_artifacts::MongoDocumentStore::new(db.clone())
            .prepare_reclamation(namespace)
            .await
            .map_err(|_| "document reclamation generation activation refused")?;
    }
    Ok(())
}
