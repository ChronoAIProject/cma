//! Definitions that move to `cma-agent-manager`.

use super::*;

pub(in super::super) async fn execute(arguments: &[String]) -> Result<Value> {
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
    let extra = serving_schema::load(&db).await?;
    let manifest = plan.manifest()?;
    let operator = || cma_service_migrations::operator_role(&name, atomic_lifecycle::LEDGER);
    if print {
        let role = match arguments {
            [_, _] => plan.role(&extra, &name, true),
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
    let writer = || plan.role(&extra, &name, true);
    let (required, permitted) = match arguments.first().map(String::as_str) {
        Some("--migration-plan") => (plan.role(&extra, &name, false), writer()),
        Some("--migration-status") => (plan.role(&extra, &name, false), writer()),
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
                && configuration.inspect(&db, &extra).await?;
            runner.plan(manifest, ready).await
        }
        [command, _] if command == "--migration-status" => {
            let mut status = lifecycle_history::status(&runner, &db, ID).await?;
            let idle = status["active"].is_null()
                && status["pending_effect"].is_null()
                && status["latest_attempt"]["outcome"] != "running";
            let inspection = async {
                let configuration = preparation()?;
                Ok::<_, &'static str>(
                    schema_prepared(&db, &plan, &configuration).await?
                        && configuration.inspect(&db, &extra).await?,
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
                &extra,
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
