//! Generation-owned OpenAPI initialization.
use super::*;
use std::sync::OnceLock;

type Outcome = Arc<OnceLock<Result<(), String>>>;

#[derive(Default)]
pub(super) struct OpenApi {
    outcome: Outcome,
    worker: Option<tokio::task::JoinHandle<()>>,
}

impl OpenApi {
    pub(super) fn protect(&self, app: Router) -> Router {
        app.layer(axum::middleware::from_fn_with_state(
            self.outcome.clone(),
            protect,
        ))
    }

    pub(super) fn start(&mut self, dependency: Dependency, warm: impl FnOnce() + Send + 'static) {
        let outcome = self.outcome.clone();
        self.worker = Some(tokio::task::spawn_blocking(move || {
            let result =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(warm)).map_err(|panic| {
                    let reason = panic
                        .downcast_ref::<String>()
                        .map(String::as_str)
                        .or_else(|| panic.downcast_ref::<&str>().copied())
                        .unwrap_or("initializer panicked");
                    format!("OpenAPI cache initialization failed: {reason}")
                });
            let failed = result.is_err();
            let _ = outcome.set(result);
            if failed {
                dependency.incompatible();
            }
        }));
    }

    /// A running blocking task cannot be aborted by Tokio. Report an
    /// unconfirmed drain so the generation cannot be replaced.
    pub(super) async fn join(&mut self, deadline: Clock) -> Result<(), String> {
        let Some(worker) = &mut self.worker else {
            return Ok(());
        };
        match timeout_at(deadline, &mut *worker).await {
            Ok(Ok(())) => self
                .outcome
                .get()
                .cloned()
                .ok_or("OpenAPI warmup outcome is missing")?,
            Ok(Err(error)) => Err(format!("OpenAPI warmup join failed: {error}")),
            Err(_) => {
                worker.abort();
                Err("OpenAPI warmup shutdown could not be confirmed".into())
            }
        }
    }
}

async fn protect(
    axum::extract::State(outcome): axum::extract::State<Outcome>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::response::IntoResponse as _;
    if matches!(
        request.uri().path(),
        "/openapi.json" | "/agent-manager/openapi.json"
    ) && !matches!(outcome.get(), Some(Ok(())))
    {
        return axum::http::StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    next.run(request).await
}
