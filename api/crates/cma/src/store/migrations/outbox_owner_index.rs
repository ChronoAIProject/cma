//! Explicit command for the outbox debt owner index under the Agent Manager
//! lifecycle ledger. Warm Pool v2 lists it as its only prerequisite. The runner
//! also registers convergence-safety, so the ledger refuses this migration until
//! that prerequisite has completed. All lifecycle migrations share one ledger
//! lock, so an interrupted apply must be reconcilable here or it blocks them all.
use cma_service_auth::mongodb_authority::{verify_shared_schema, MongoAuthorityMode};
use cma_service_migrations::{atomic_lifecycle, Release, Runner};
use mongodb::bson::doc;
use serde_json::{json, Value};

use super::{
    lifecycle_history, migration_client, migration_database_name, startup_schema,
    verify_lifecycle_role_scope, Result,
};

pub(super) const ID: &str = Runner::OUTBOX_OWNER_INDEX_MIGRATION_ID;

#[derive(Debug, PartialEq, Eq)]
enum Command<'a> {
    Plan,
    Status,
    Apply(&'a str, &'a str),
    Reconcile(&'a str, i64, &'a str, &'a str),
}

impl<'a> Command<'a> {
    fn parse(arguments: &'a [String]) -> Result<Self> {
        let values = arguments.iter().map(String::as_str).collect::<Vec<_>>();
        match values.as_slice() {
            ["--migration-plan", ID] => Ok(Self::Plan),
            ["--migration-status", ID] => Ok(Self::Status),
            ["--migration-apply", ID, checksum, image] => Ok(Self::Apply(checksum, image)),
            ["--migration-reconcile", ID, attempt, fence, effect, evidence] => Ok(Self::Reconcile(
                attempt,
                fence.parse().map_err(|_| "invalid fence")?,
                effect,
                evidence,
            )),
            _ => Err("unsupported migration command or arguments"),
        }
    }
}

pub(super) async fn execute(arguments: &[String]) -> Result<Value> {
    let command = Command::parse(arguments)?;
    let name = migration_database_name()?;
    let mode = MongoAuthorityMode::from_env("CHRONO_MONGODB_AUTHORITY_MODE")?;
    let database = migration_client(&name).await?.database(&name);
    let status = database
        .run_command(doc! {"connectionStatus":1, "showPrivileges":true})
        .await
        .map_err(|_| "database authority unavailable")?;
    // The lifecycle writer role already carries the outbox debt index grants.
    let permitted = if matches!(command, Command::Reconcile(..)) {
        cma_service_migrations::operator_role(&name, atomic_lifecycle::LEDGER)
    } else {
        atomic_lifecycle::role(&name, true)
    };
    let required = match command {
        Command::Plan => atomic_lifecycle::role(&name, false),
        Command::Status => doc! {"privileges": [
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
    match command {
        Command::Plan => runner.plan_outbox_owner_index().await,
        Command::Status => lifecycle_history::status(&runner, &database, ID).await,
        Command::Apply(checksum, image) => {
            let source = option_env!("CHRONO_BUILD_SHA").unwrap_or("development");
            runner
                .apply_outbox_owner_index(checksum, Release { source, image })
                .await
        }
        Command::Reconcile(attempt, fence, effect, evidence) => {
            let manifest = runner.manifest(ID)?;
            runner
                .reconcile(manifest, attempt, fence, effect, evidence)
                .await?;
            Ok(json!({"migration": ID, "outcome": "reconciled"}))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn owner_index_commands_parse_only_their_own_migration() {
        assert_eq!(ID, "atomic-lifecycle-v2-outbox-owner-index");
        let plan = args(&["--migration-plan", ID]);
        assert_eq!(Command::parse(&plan), Ok(Command::Plan));
        let status = args(&["--migration-status", ID]);
        assert_eq!(Command::parse(&status), Ok(Command::Status));
        let apply = args(&["--migration-apply", ID, "abc", "image@sha256:def"]);
        assert_eq!(
            Command::parse(&apply),
            Ok(Command::Apply("abc", "image@sha256:def"))
        );
        let reconcile = args(&["--migration-reconcile", ID, "a1", "7", "apply", "ev"]);
        assert_eq!(
            Command::parse(&reconcile),
            Ok(Command::Reconcile("a1", 7, "apply", "ev"))
        );
        for refused in [
            args(&["--migration-plan", atomic_lifecycle::MIGRATION_ID]),
            args(&[
                "--migration-plan",
                cma_service_migrations::warm_pool_v2::MIGRATION_ID,
            ]),
            args(&["--migration-activate", ID, "ev"]),
            args(&["--migration-apply", ID, "abc"]),
            args(&["--migration-apply", ID, "abc", "image", "extra"]),
            args(&["--migration-reconcile", ID, "a1", "x", "apply", "ev"]),
            args(&["--print-migration-role", ID]),
        ] {
            assert!(Command::parse(&refused).is_err(), "{refused:?}");
        }
    }
}
