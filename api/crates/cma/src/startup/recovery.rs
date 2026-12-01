//! Own the public listener independently of any Mongo-backed service generation.
mod dependency;
mod gate;
mod generation;

pub(crate) use dependency::{observe_mongo_request_error, observe_mongo_startup_error, Dependency};

use super::*;
use axum::{routing::get, Router};
use gate::Gate;
use mongodb::{bson::doc, options::ReadPreference};
use tokio::time::{timeout, timeout_at, Instant as Clock};

const FIRST_BACKOFF: Duration = Duration::from_millis(250);
const MAX_BACKOFF: Duration = Duration::from_secs(4);
const PROBE_SELECTION: Duration = Duration::from_secs(2);
const PRESTOP_LIMIT: Duration = Duration::from_secs(23);

fn recovery_enabled(config: &Config) -> bool {
    config.features.am_startup_health_serving && config.features.am_failure_containment_enabled
}

pub(super) async fn serve(
    config: Config,
    settings: &effective_config::Publication,
    task_cohorts: telemetry::task_cohort::Cache,
    startup_started: Instant,
    #[cfg(feature = "qualification-hooks")] qualification: Option<crate::qualification::Options>,
) -> Result<(), String> {
    let listener = bind(config.bind).await?;
    serve_on(
        listener,
        config,
        settings,
        task_cohorts,
        startup_started,
        #[cfg(feature = "qualification-hooks")]
        qualification,
    )
    .await
}

async fn serve_on(
    listener: TcpListener,
    config: Config,
    settings: &effective_config::Publication,
    task_cohorts: telemetry::task_cohort::Cache,
    startup_started: Instant,
    #[cfg(feature = "qualification-hooks")] qualification: Option<crate::qualification::Options>,
) -> Result<(), String> {
    let gate = Gate::new();
    let mut local = Router::new()
        .route("/live", get(crate::health::liveness))
        .route("/livez", get(crate::health::liveness))
        .merge(crate::health::build_info_router());
    if config.agent_manager_replicas.is_some() {
        let drain = gate.clone();
        local = local.merge(agent_manager::relay::process_drain(
            config
                .auth_encryption_key
                .agent_manager_signing_key(&config.deployment_id),
            move || {
                let drain = drain.clone();
                Box::pin(async move { drain.drain().await })
            },
        ));
    }
    let app = local.merge(gate.router());
    listening(&config);
    let (http_stop, http_signal) = watch::channel(false);
    let mut server = http_server(listener, app, config.http_connection_max_age, http_signal);
    let owner = async {
        let result = supervise(
            &config,
            settings,
            &task_cohorts,
            &gate,
            startup_started,
            #[cfg(feature = "qualification-hooks")]
            qualification,
        )
        .await;
        gate.close();
        gate.drained(&result);
        result
    };
    tokio::pin!(owner);
    let signal = shutdown::shutdown_signal();
    tokio::pin!(signal);
    let owner_result = tokio::select! {
        biased;
        () = &mut signal => {
            gate.close();
            tokio::select! {
                result = &mut owner => result,
                result = &mut server => return http_result(result).and(owner.await),
            }
        },
        result = &mut server => {
            gate.close_for(agent_manager::DrainCause::HttpFailure);
            return http_result(result).and(owner.await)
                .and(Err("HTTP server exited before the recovery supervisor".into()));
        },
        result = &mut owner => result,
    };
    http_stop.send_replace(true);
    let limit = if owner_result.is_err() || config.features.am_failure_containment_enabled {
        shutdown::CONTAINED_HTTP_LIMIT
    } else {
        HTTP_DRAIN_TIMEOUT
    };
    owner_result.and(match timeout(limit, &mut server).await {
        Ok(result) => http_result(result),
        Err(_) => Err("HTTP server exceeded its shutdown drain deadline".into()),
    })
}

async fn supervise(
    config: &Config,
    settings: &effective_config::Publication,
    task_cohorts: &telemetry::task_cohort::Cache,
    gate: &Gate,
    startup_started: Instant,
    #[cfg(feature = "qualification-hooks")] qualification: Option<crate::qualification::Options>,
) -> Result<(), String> {
    if !recovery_enabled(config) {
        return generation::serve(
            config,
            settings,
            gate,
            task_cohorts,
            None,
            startup_started,
            #[cfg(feature = "qualification-hooks")]
            qualification,
        )
        .await
        .map(|_| ());
    }
    let topology = Dependency::default();
    let database = tokio::select! {
        biased;
        () = gate.stopped() => return Ok(()),
        result = timeout(Duration::from_secs(10), dependency::OBSERVE.scope(topology.clone(), connect_probe(config))) => {
            result.map_err(|_| "MongoDB startup configuration exceeded its deadline")??
        }
    };
    let probe = StartupProbe { database, topology };
    let mut number = 0;
    let mut backoff = FIRST_BACKOFF;
    while await_mongo(&probe, gate, number).await? {
        number += 1;
        tracing::info!(
            generation = number,
            phase = "building",
            "Agent Manager service generation"
        );
        let result = generation::serve(
            config,
            settings,
            gate,
            task_cohorts,
            Some(&probe),
            startup_started,
            #[cfg(feature = "qualification-hooks")]
            qualification.clone(),
        )
        .await;
        match result? {
            generation::Outcome::Stopped => return Ok(()),
            generation::Outcome::Retry => {
                if !retry_delay(gate, backoff).await {
                    break;
                }
                backoff = (backoff * 2).min(MAX_BACKOFF);
            }
        }
    }
    Ok(())
}

async fn connect_probe(config: &Config) -> Result<mongodb::Database, String> {
    crate::store::mongo::MongoReadiness::startup_database(
        &config.mongodb_uri,
        &config.mongodb_database,
        PROBE_SELECTION,
    )
    .await
    .map_err(|_| "MongoDB startup probe configuration is invalid".into())
}

struct StartupProbe {
    database: mongodb::Database,
    topology: Dependency,
}

enum Probe {
    Available,
    Temporary,
}

async fn check_primary(probe: &mongodb::Database) -> Result<Probe, String> {
    // Server selection has its own deadline. An unanswered command is
    // abandoned as unclassified so it cannot cause endless cold-start retries.
    match timeout(
        Duration::from_secs(3),
        probe
            .run_command(doc! {"ping": 1})
            .selection_criteria(ReadPreference::Primary.into()),
    )
    .await
    {
        Ok(Ok(_)) => Ok(Probe::Available),
        Ok(Err(error)) if dependency::temporary(&error) => Ok(Probe::Temporary),
        _ => Err("MongoDB startup probe did not establish a usable dependency".into()),
    }
}

async fn await_mongo(probe: &StartupProbe, gate: &Gate, generation: u64) -> Result<bool, String> {
    let mut backoff = FIRST_BACKOFF;
    let started = Clock::now();
    loop {
        let check = tokio::select! {
            biased;
            () = gate.stopped() => return Ok(false),
            () = probe.topology.failed() => return Err("MongoDB startup topology is incompatible".into()),
            check = check_primary(&probe.database) => check?,
        };
        if matches!(check, Probe::Available) {
            return Ok(true);
        }
        tracing::info!(
            generation,
            reason = "mongo_selection",
            elapsed_ms = started.elapsed().as_millis(),
            retry_ms = backoff.as_millis(),
            "Agent Manager waiting for MongoDB"
        );
        if !retry_delay(gate, backoff).await {
            return Ok(false);
        }
        backoff = (backoff * 2).min(MAX_BACKOFF);
    }
}

async fn retry_delay(gate: &Gate, backoff: Duration) -> bool {
    let random = uuid::Uuid::new_v4().as_u128() as u64;
    let jitter = Duration::from_millis(random % (backoff.as_millis() as u64 / 4));
    tokio::select! {
        biased;
        () = gate.stopped() => false,
        () = tokio::time::sleep((backoff + jitter).min(MAX_BACKOFF)) => true,
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) async fn supervise_fixture(
    config: &Config,
    listener: TcpListener,
) -> Result<(), String> {
    let settings = effective_config::Publication::empty();
    // The disposable provider has no native pools. Keep all recovery and
    // membership transitions on the same path as the process listener.
    NO_NATIVE_WARM_POOL_FIXTURE
        .scope(
            (),
            serve_on(
                listener,
                config.clone(),
                &settings,
                telemetry::task_cohort::Cache::default(),
                Instant::now(),
                #[cfg(feature = "qualification-hooks")]
                None,
            ),
        )
        .await
}
