//! Cutover prerequisites whose identities come from the current deployment.
use mongodb::Database;

use crate::{
    config::{
        deployment_id_from_lookup, migration_flag, CreationOutcomesConfig, DefaultProfileConfig,
    },
    store::{
        creation_outcomes::CreationOutcomes, runtime_routing::MongoRuntimeRouting,
        settings_defaults::InitialSettings, MongoRegistrationCapacityStore,
    },
};

use super::{serving_schema, Plan, Result};

pub(super) struct Preparation {
    pub(super) settings: InitialSettings,
    pub(super) profiles: DefaultProfileConfig,
    native: Option<String>,
    admissions: bool,
    coverage: Option<CreationOutcomesConfig>,
    pub(super) containment: bool,
    reclamation: Option<String>,
    allocation_buckets: bool,
    warm_pool_v2: bool,
    account_deletion: bool,
    notifications: bool,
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
            let storage = crate::config::document_storage_config(lookup)?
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
            allocation_buckets: migration_flag(lookup, "CHRONO_USAGE_ALLOCATION_ROLLUPS_ENABLED")?,
            warm_pool_v2: migration_flag(lookup, "CHRONO_WARM_POOL_V2_ENABLED")?,
            account_deletion: migration_flag(lookup, "CHRONO_ACCOUNT_DELETION_ENABLED")?,
            notifications: notification_schema_enabled(lookup)?,
        })
    }

    fn serving_requirements(&self) -> serving_schema::Requirements {
        serving_schema::Requirements {
            allocation_buckets: self.allocation_buckets,
            shared_observation: true,
            runtime_release: true,
            cold_pool_retirement: true,
            warm_pool_v2: self.warm_pool_v2,
            account_deletion: self.account_deletion,
            notifications: self.notifications,
        }
    }

    pub(super) async fn inspect(&self, db: &Database, serving: &Plan) -> Result<bool> {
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
            if !crate::document_artifacts::document_store(db.clone())
                .reclamation_prepared(namespace.clone())
                .await
                .map_err(|_| "document reclamation observation failed")?
            {
                return Ok(false);
            }
        }
        serving_schema::inspect(db, serving, self.serving_requirements()).await
    }

    pub(super) async fn apply(&self, db: &Database, serving: &Plan) -> Result<()> {
        let requirements = self.serving_requirements();
        if !serving_schema::inspect(db, serving, requirements).await? {
            serving_schema::apply(db, serving, requirements).await?;
        }
        if let Some(deployment) = &self.native {
            MongoRuntimeRouting::prepare_native_cutover(db, deployment)
                .await
                .map_err(|error| {
                    tracing::warn!(%error, "native cutover preparation failed");
                    "startup migration prerequisite failed"
                })?;
        }
        if self.admissions {
            MongoRegistrationCapacityStore::prepare_activation(db, self.settings)
                .await
                .map_err(|error| {
                    tracing::warn!(%error, "registration capacity preparation failed");
                    "startup migration prerequisite failed"
                })?;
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
            crate::document_artifacts::document_store(db.clone())
                .prepare_reclamation(namespace.clone())
                .await
                .map_err(|error| {
                    tracing::warn!(%error, "document reclamation preparation failed");
                    "startup migration prerequisite failed"
                })?;
        }
        Ok(())
    }
}

// formal: blocked — Read the automatic switch only if the manual switch did not require the schema. | Fallible deployment switch reads and the Notifications rule | Read the manual switch first and consult the automatic switch only when the rule requests it. | store::migrations::startup_schema::deployment::tests::notification_schema_checks_the_automatic_switch_only_when_needed
fn notification_schema_enabled(
    lookup: &mut impl FnMut(&str) -> std::result::Result<Option<String>, String>,
) -> std::result::Result<bool, String> {
    let manual = migration_flag(lookup, "CHRONO_NOTIFICATIONS_ENABLED")?;
    match cma_notifications::rules::notification_schema_requirement(manual, None) {
        Some(required) => Ok(required),
        None => migration_flag(lookup, "CHRONO_AUTOMATIC_NOTIFICATIONS_ENABLED"),
    }
}

#[cfg(test)]
mod tests {
    use super::notification_schema_enabled;

    #[test]
    fn notification_schema_checks_the_automatic_switch_only_when_needed() {
        let mut enabled = |key: &str| {
            assert_eq!(key, "CHRONO_NOTIFICATIONS_ENABLED");
            Ok(Some("true".into()))
        };
        assert_eq!(notification_schema_enabled(&mut enabled), Ok(true));

        for automatic in [false, true] {
            let mut calls = Vec::new();
            let mut lookup = |key: &str| {
                calls.push(key.to_owned());
                Ok((key == "CHRONO_AUTOMATIC_NOTIFICATIONS_ENABLED")
                    .then(|| automatic.to_string()))
            };
            assert_eq!(notification_schema_enabled(&mut lookup), Ok(automatic));
            assert_eq!(
                calls,
                [
                    "CHRONO_NOTIFICATIONS_ENABLED",
                    "CHRONO_AUTOMATIC_NOTIFICATIONS_ENABLED",
                ],
            );
        }

        let mut unreadable = |key: &str| {
            assert_eq!(key, "CHRONO_NOTIFICATIONS_ENABLED");
            Err("manual switch unreadable".to_owned())
        };
        assert_eq!(
            notification_schema_enabled(&mut unreadable),
            Err("manual switch unreadable".to_owned()),
        );
    }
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
