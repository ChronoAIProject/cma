use super::*;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum LifecycleCommand<'a> {
    Plan,
    Status(&'a str),
    Apply(&'a str, &'a str),
    Activate(&'a str),
    Reconcile(&'a str, &'a str, i64, &'a str, &'a str),
    PrintRole,
    PrintOperatorRole,
}

impl<'a> LifecycleCommand<'a> {
    pub(super) fn parse(arguments: &'a [String]) -> Result<Self> {
        let values = arguments.iter().map(String::as_str).collect::<Vec<_>>();
        use atomic_lifecycle::{MIGRATION_ID, REVIVE_DRAIN_BOOTSTRAP_ID};
        match values.as_slice() {
            ["--migration-plan", MIGRATION_ID] => Ok(Self::Plan),
            ["--migration-status", id @ (MIGRATION_ID | REVIVE_DRAIN_BOOTSTRAP_ID)] => {
                Ok(Self::Status(id))
            }
            ["--migration-status", id @ lifecycle_history::WAVE_ONE_ID] => Ok(Self::Status(id)),
            ["--migration-apply", MIGRATION_ID, checksum, image] => {
                Ok(Self::Apply(checksum, image))
            }
            ["--migration-activate", MIGRATION_ID, evidence] => Ok(Self::Activate(evidence)),
            ["--migration-reconcile", id @ (MIGRATION_ID | REVIVE_DRAIN_BOOTSTRAP_ID), attempt, fence, effect, evidence] => {
                Ok(Self::Reconcile(
                    id,
                    attempt,
                    fence.parse().map_err(|_| "invalid fence")?,
                    effect,
                    evidence,
                ))
            }
            ["--print-migration-role", MIGRATION_ID] => Ok(Self::PrintRole),
            ["--print-migration-role", MIGRATION_ID, "--operator"] => Ok(Self::PrintOperatorRole),
            _ => Err("unsupported migration command or arguments"),
        }
    }
}

pub(super) async fn execute_lifecycle(arguments: &[String]) -> Result<Value> {
    use cma_service_auth::mongodb_authority::{verify_shared_schema, MongoAuthorityMode};
    use LifecycleCommand::*;

    let command = LifecycleCommand::parse(arguments)?;
    let name = migration_database_name()?;
    let operator = || cma_service_migrations::operator_role(&name, atomic_lifecycle::LEDGER);
    let writer = || atomic_lifecycle::role(&name, true);
    match command {
        PrintRole => return serde_json::to_value(writer()).map_err(|_| "role encoding"),
        PrintOperatorRole => return serde_json::to_value(operator()).map_err(|_| "role encoding"),
        _ => {}
    }
    let mode = MongoAuthorityMode::from_env("CHRONO_MONGODB_AUTHORITY_MODE")?;
    let database = migration_client(&name).await?.database(&name);
    let status = database
        .run_command(doc! {"connectionStatus":1, "showPrivileges":true})
        .await
        .map_err(|_| "database authority unavailable")?;
    let permitted = if matches!(command, Activate(_) | Reconcile(..)) {
        operator()
    } else {
        writer()
    };
    let required = match command {
        Plan => atomic_lifecycle::role(&name, false),
        Status(_) => doc! {"privileges": [
            {"resource": {"db": &name, "collection": atomic_lifecycle::LEDGER}, "actions": ["find"]},
        ]},
        _ => permitted.clone(),
    };
    verify_shared_schema(&status, &name, &required)
        .map_err(|_| "migration database authority is insufficient")?;
    if mode == MongoAuthorityMode::Isolated {
        verify_lifecycle_role_scope(&status, &permitted)?;
    }
    let runner = startup_schema::lifecycle_runner(&database).await?;
    let manifest = runner.manifest(atomic_lifecycle::MIGRATION_ID)?;
    match command {
        Plan => atomic_lifecycle::plan(&runner).await,
        Status(id) => lifecycle_history::status(&runner, &database, id).await,
        Apply(checksum, image) => {
            atomic_lifecycle::apply(
                &runner,
                checksum,
                Release {
                    source: option_env!("CHRONO_BUILD_SHA").unwrap_or("development"),
                    image,
                },
            )
            .await
        }
        Activate(evidence) => {
            runner.activate(evidence).await?;
            Ok(json!({"migration":manifest.id,"outcome":"activated"}))
        }
        Reconcile(id, attempt, fence, effect, evidence) => {
            let manifest = runner.manifest(id)?;
            runner
                .reconcile(manifest, attempt, fence, effect, evidence)
                .await?;
            Ok(json!({"migration":manifest.id,"outcome":"reconciled"}))
        }
        PrintRole | PrintOperatorRole => unreachable!("role commands return before connecting"),
    }
}

pub(super) fn verify_lifecycle_role_scope(
    status: &mongodb::bson::Document,
    permitted: &mongodb::bson::Document,
) -> Result<()> {
    const REFUSED: &str = "migration credential has unreviewed authority";
    let permitted = permitted.get_array("privileges").map_err(|_| REFUSED)?;
    let grants = status
        .get_document("authInfo")
        .and_then(|info| info.get_array("authenticatedUserPrivileges"))
        .map_err(|_| REFUSED)?;
    for grant in grants {
        let grant = grant.as_document().ok_or(REFUSED)?;
        let resource = grant.get_document("resource").map_err(|_| REFUSED)?;
        let actions = grant.get_array("actions").map_err(|_| REFUSED)?;
        let allowed = permitted
            .iter()
            .filter_map(|entry| entry.as_document())
            .find(|entry| entry.get_document("resource").ok() == Some(resource))
            .ok_or(REFUSED)?
            .get_array("actions")
            .map_err(|_| REFUSED)?;
        if actions.iter().any(|action| !allowed.contains(action)) {
            return Err(REFUSED);
        }
    }
    Ok(())
}
