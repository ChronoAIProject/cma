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
    let hold = if gate.publish(service.clone()) {
        let hold = coverage_hold(&mut shutdown, dependency, outcomes);
        openapi.start(dependency.clone(), layer1_public::rest::openapi_cache::warm);
        tokio::select! {
            biased;
            () = gate.stopped() => (),
            () = dependency.failed() => (),
        }
        hold
    } else {
        None
    };
    drain::teardown_with_openapi(config, gate, service, None, shutdown, &mut openapi).await?;
    confirm_coverage_hold(hold).await?;
    Ok(Outcome::Stopped)
}

pub(super) type CoverageHold = tokio::sync::oneshot::Receiver<Result<(), String>>;

pub(super) fn coverage_hold(
    shutdown: &mut ShutdownCoordinator,
    dependency: &Dependency,
    outcomes: Option<Arc<CreationOutcomes>>,
) -> Option<CoverageHold> {
    let outcomes = outcomes.filter(|outcomes| outcomes.has_pending_startup_hold())?;
    Some(track_coverage_hold(shutdown, dependency, async move {
        outcomes
            .persist_startup_hold()
            .await
            .map_err(|error| error.to_string())
    }))
}

fn track_coverage_hold(
    shutdown: &mut ShutdownCoordinator,
    dependency: &Dependency,
    write: impl std::future::Future<Output = Result<(), String>> + Send + 'static,
) -> CoverageHold {
    let dependency = dependency.clone();
    let (send, result) = tokio::sync::oneshot::channel();
    shutdown.push(
        "creation_coverage_hold",
        tokio::spawn(async move {
            let outcome = write
                .await
                .map_err(|error| format!("Creation coverage hold could not be persisted: {error}"));
            let failed = outcome.is_err();
            let _ = send.send(outcome);
            if failed {
                dependency.incompatible();
            }
        }),
    );
    result
}

pub(super) async fn confirm_coverage_hold(hold: Option<CoverageHold>) -> Result<(), String> {
    match hold {
        Some(outcome) => outcome
            .await
            .map_err(|_| "Creation coverage hold drain was not confirmed".to_owned())?,
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn draining_a_failed_coverage_hold_reports_its_late_error() {
        let mut shutdown = ShutdownCoordinator::new();
        let dependency = Dependency::default();
        let (release, held) = tokio::sync::oneshot::channel();
        let hold = track_coverage_hold(&mut shutdown, &dependency, async move {
            held.await.unwrap();
            Err("fixture write refused".into())
        });
        shutdown.signal();
        assert!(!dependency.has_failed());
        release.send(()).unwrap();
        shutdown
            .drain_contained_workers(Clock::now() + PRESTOP_LIMIT)
            .await
            .unwrap();
        assert_eq!(
            confirm_coverage_hold(Some(hold)).await,
            Err("Creation coverage hold could not be persisted: fixture write refused".into())
        );
        assert!(dependency.has_failed());
    }
}
