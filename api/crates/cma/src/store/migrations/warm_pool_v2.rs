//! Explicit command for the Warm Pool v2 successor migration under the Agent
//! Manager lifecycle ledger. The runner also registers convergence-safety, so
//! the ledger refuses this migration until its prerequisite has completed.
use cma_service_auth::mongodb_authority::{verify_shared_schema, MongoAuthorityMode};
use cma_service_migrations::{atomic_lifecycle, warm_pool_v2, Release};
use mongodb::bson::doc;
use serde_json::{json, Value};

use super::{
    lifecycle_history, migration_client, migration_database_name, startup_schema,
    verify_lifecycle_role_scope, Result,
};

pub(super) const ID: &str = warm_pool_v2::MIGRATION_ID;

#[derive(Debug, PartialEq, Eq)]
enum Command<'a> {
    Plan,
    Status,
    Apply(&'a str, &'a str),
    Reconcile(&'a str, i64, &'a str, &'a str),
    PrintRole,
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
            ["--print-migration-role", ID] => Ok(Self::PrintRole),
            _ => Err("unsupported migration command or arguments"),
        }
    }
}

pub(super) async fn execute(arguments: &[String]) -> Result<Value> {
    let command = Command::parse(arguments)?;
    let name = migration_database_name()?;
    // The lifecycle writer role already carries the Warm Pool v2 grants.
    let writer = || atomic_lifecycle::role(&name, true);
    if command == Command::PrintRole {
        return serde_json::to_value(writer()).map_err(|_| "role encoding");
    }
    let mode = MongoAuthorityMode::from_env("CHRONO_MONGODB_AUTHORITY_MODE")?;
    let database = migration_client(&name).await?.database(&name);
    let status = database
        .run_command(doc! {"connectionStatus":1, "showPrivileges":true})
        .await
        .map_err(|_| "database authority unavailable")?;
    let permitted = if matches!(command, Command::Reconcile(..)) {
        cma_service_migrations::operator_role(&name, atomic_lifecycle::LEDGER)
    } else {
        writer()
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
    let connection_authority =
        if std::env::var("CHRONO_MIGRATION_CONNECTION_EVIDENCE").as_deref() == Ok("1") {
            let set_name = database
                .run_command(doc! {"hello": 1})
                .await
                .ok()
                .and_then(|hello| hello.get_str("setName").ok().map(str::to_owned));
            status.get_document("authInfo").ok().map(|auth| {
                json!({
                    "database": database.name(),
                    "set_name": set_name,
                    "authInfo": {
                        "authenticatedUsers": auth.get_array("authenticatedUsers").ok(),
                        "authenticatedUserRoles": auth.get_array("authenticatedUserRoles").ok(),
                    },
                })
            })
        } else {
            None
        };
    let runner = startup_schema::lifecycle_runner(&database).await?;
    let mut reply = match command {
        Command::Plan => warm_pool_v2::plan(&runner).await,
        Command::Status => lifecycle_history::status(&runner, &database, ID).await,
        Command::Apply(checksum, image) => {
            let source = option_env!("CHRONO_BUILD_SHA").unwrap_or("development");
            warm_pool_v2::apply(&runner, checksum, Release { source, image }).await
        }
        Command::Reconcile(attempt, fence, effect, evidence) => {
            let manifest = runner.manifest(ID)?;
            runner
                .reconcile(manifest, attempt, fence, effect, evidence)
                .await?;
            Ok(json!({"migration": ID, "outcome": "reconciled"}))
        }
        Command::PrintRole => unreachable!("role commands return before connecting"),
    }?;
    if let (Some(authority), Some(object)) = (connection_authority, reply.as_object_mut()) {
        object.insert("connection_authority".into(), authority);
    }
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn wp0_commands_parse_only_their_own_migration() {
        let plan = args(&["--migration-plan", ID]);
        assert_eq!(Command::parse(&plan), Ok(Command::Plan));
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
            args(&["--migration-activate", ID, "ev"]),
            args(&["--migration-apply", ID, "abc"]),
            args(&["--migration-reconcile", ID, "a1", "x", "apply", "ev"]),
        ] {
            assert!(Command::parse(&refused).is_err(), "{refused:?}");
        }
    }
}
