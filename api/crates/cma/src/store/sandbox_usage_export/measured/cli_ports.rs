use super::CaptureStore;
use cma_usage::measured_repair_cli::run_measured_repair_command;
use mongodb::{options::ClientOptions, Client};

// formal: core — Delegate command admission to Usage and supply the environment, MongoDB authority and process output. | cma_usage::measured_repair_cli_rules::measured_repair_command
pub(crate) async fn run_repair_command(arguments: &[String]) -> bool {
    let lookup = |key| std::env::var(key).map_err(|_| "explicit repair configuration required");
    let result = run_measured_repair_command(
        arguments,
        lookup,
        async |name, namespace, owner_issuer| {
            let config = crate::config::UsageCaptureConfig {
                completeness_enabled: false,
                namespace,
                owner_issuer,
            };
            let authority = cma_service_auth::mongodb_authority::MongoAuthorityMode::from_env(
                "CHRONO_MONGODB_AUTHORITY_MODE",
            )?;
            let mut options = ClientOptions::parse(lookup("CHRONO_MONGODB_URI")?)
                .await
                .map_err(|_| "database configuration unavailable")?;
            options.max_pool_size = Some(4);
            options.server_selection_timeout = Some(std::time::Duration::from_secs(5));
            let client =
                Client::with_options(options).map_err(|_| "database configuration unavailable")?;
            crate::store::isolation::verify_with_authority(&client.database(&name), authority)
                .await
                .map_err(|_| "Agent Manager authority required")?;
            CaptureStore::open(&client, &name, config)
                .await
                .map_err(|_| "usage schema requires explicit preparation")
        },
        async |store: CaptureStore, request, apply| store.repair_measured(&request, apply).await,
    )
    .await;
    match result {
        None => false,
        Some(Ok(report)) => {
            let report =
                serde_json::json!({"complete": report.complete, "dry_run": report.dry_run});
            println!("{report}");
            true
        }
        Some(Err(error)) => {
            eprintln!("{error}");
            std::process::exit(2);
        }
    }
}
