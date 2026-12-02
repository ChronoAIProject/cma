use super::*;
use crate::store::creation_outcomes::CreationOutcomes;
use std::sync::Arc;

pub(super) async fn serve(
    config: &Config,
    gate: &Gate,
    probe: &StartupProbe,
    dependency: &Dependency,
    router: Router,
    outcomes: Option<Arc<CreationOutcomes>>,
) -> Result<Outcome, String> {
    let account_schema = during_startup(Some(dependency), async {
        crate::store::migrations::startup_schema::verify_accounts(&probe.database)
            .await
            .map_err(str::to_owned)
    });
    match finish_startup(gate, None, account_schema).await? {
        Ok(()) => (),
        Err(error) => return retry_if_temporary(Some(dependency), gate, error),
    }
    let app = with_request_context(with_cors(router, config.cors_origins.clone()));
    let mut openapi = OpenApi::default();
    let service = gate::Generation::new(openapi.protect(app), None, None, None);
    let mut shutdown = ShutdownCoordinator::new();
    if gate.publish(service.clone()) {
        coverage_hold(&mut shutdown, dependency, outcomes);
        openapi.start(dependency.clone(), layer1_public::rest::openapi_cache::warm);
        tokio::select! {
            biased;
            () = gate.stopped() => (),
            () = dependency.failed() => (),
        }
    }
    drain::teardown_with_openapi(config, gate, service, None, shutdown, &mut openapi).await?;
    Ok(Outcome::Stopped)
}

pub(super) fn coverage_hold(
    shutdown: &mut ShutdownCoordinator,
    dependency: &Dependency,
    outcomes: Option<Arc<CreationOutcomes>>,
) {
    let Some(outcomes) = outcomes.filter(|outcomes| outcomes.has_pending_startup_hold()) else {
        return;
    };
    let dependency = dependency.clone();
    shutdown.push(
        "creation_coverage_hold",
        tokio::spawn(async move {
            if let Err(error) = outcomes.persist_startup_hold().await {
                tracing::error!(%error, "Creation coverage hold could not be persisted");
                dependency.incompatible();
            }
        }),
    );
}
