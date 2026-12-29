//! Request-level activity recording at the composed HTTP boundary.

use std::sync::Arc;

use crate::{
    agent_manager::relay::{ChargedQueuedCancellation, DeferQueuedCancellationActivity},
    startup::admission::{unavailable, PostDispatch},
};
use axum::{
    extract::{MatchedPath, Request, State},
    http::{Method, StatusCode},
    middleware::Next,
    response::Response,
};
use layer1_public::{responses::v2::QueuedCancellationNeedsOwner, AuthenticatedSubject};
use layer2_core::{
    ActivityAction, ActivityOutcome, ActivityRecord, ActivityService, ActivityTarget, DetailKey,
    SubjectId,
};

pub(crate) mod gateway;
pub(crate) mod ingress;
use cma_gateway::activity::policy;
pub(crate) use cma_gateway::activity::queue;

/// Bound only the read handler. The ingress audit still owns admission,
/// verified identity binding and final disposition under generation custody.
#[derive(Clone, Copy)]
pub(crate) struct ReadDeadline(pub(crate) tokio::time::Instant);

async fn dispatch(request: Request, next: Next) -> Response {
    let Some(&ReadDeadline(until)) = request.extensions().get::<ReadDeadline>() else {
        return next.run(request).await;
    };
    tokio::select! {
        biased;
        _ = tokio::time::sleep_until(until) => unavailable("deadline"),
        response = next.run(request) => response,
    }
}

pub struct ActivityRecorder {
    activity: Arc<ActivityService>,
    sink: Option<Arc<dyn queue::ActivitySink>>,
    policy: policy::RequestAuditPolicy,
    runtime_policy: Option<Arc<cma_runtime_policy::SnapshotCell>>,
}

impl ActivityRecorder {
    #[cfg(test)]
    pub fn new(activity: Arc<ActivityService>) -> Arc<Self> {
        Self::configured(activity, None, false)
    }

    #[cfg(test)]
    pub(crate) fn with_sink(
        activity: Arc<ActivityService>,
        sink: Arc<dyn queue::ActivitySink>,
    ) -> Arc<Self> {
        Self::configured(activity, Some(sink), false)
    }
    pub(crate) fn configured(
        activity: Arc<ActivityService>,
        sink: Option<Arc<dyn queue::ActivitySink>>,
        sampling: bool,
    ) -> Arc<Self> {
        Arc::new(Self {
            activity,
            sink,
            policy: policy::RequestAuditPolicy::new(sampling),
            runtime_policy: None,
        })
    }
    pub(crate) fn with_runtime_policy(
        mut self: Arc<Self>,
        policy: Arc<cma_runtime_policy::SnapshotCell>,
    ) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("configure before sharing")
            .runtime_policy = Some(policy);
        self
    }
}

/// A routed cancellation can finish on another manager. Keep the original
/// request's audit metadata with the ingress manager until a final status exists.
#[derive(Clone)]
pub(crate) struct PendingActivity {
    recorder: Arc<ActivityRecorder>,
    method: Method,
    matched_route: Option<String>,
    started: tokio::time::Instant,
    at: String,
    actor: Option<SubjectId>,
    sampling: bool,
}

impl PendingActivity {
    fn is_usage_view_probe(&self, response: &Response) -> bool {
        response.status() == StatusCode::NOT_IMPLEMENTED
            && response
                .extensions()
                .get::<layer1_public::rest::UsageReportViewDisabled>()
                .is_some()
            && matches!(
                (&self.method, self.matched_route.as_deref()),
                (
                    &Method::GET,
                    Some("/api/v1/admin/usage/metrics/view" | "/api/v1/usage/metrics/view")
                ) | (
                    &Method::POST,
                    Some(
                        "/api/v1/admin/usage/metrics/initial/view"
                            | "/api/v1/usage/metrics/initial/view"
                    )
                )
            )
    }

    pub(crate) async fn record(self, status: StatusCode) {
        let elapsed = self.started.elapsed();
        let route = self.matched_route.as_deref().unwrap_or("unknown");
        let action = classify(&self.method, route);
        let mut activity = ActivityRecord::new(action, outcome(status))
            .on(ActivityTarget::Resource(route.to_owned()));
        activity.at = self.at;
        activity.actor = self.actor;
        if !policy::RequestAuditPolicy::new(self.sampling).retain(
            &self.method,
            self.matched_route.as_deref(),
            status,
            &activity,
        ) {
            return;
        }
        if matches!(
            self.method,
            Method::GET
                | Method::HEAD
                | Method::POST
                | Method::PUT
                | Method::PATCH
                | Method::DELETE
        ) {
            activity
                .detail
                .record(DetailKey::RequestMethod, self.method.as_str());
            activity.detail.record(DetailKey::RequestRoute, route);
            activity
                .detail
                .record(DetailKey::HttpStatus, status.as_u16().to_string());
            activity
                .detail
                .record(DetailKey::DurationMs, elapsed.as_millis().to_string());
        }
        if let Some(sink) = &self.recorder.sink {
            sink.try_enqueue(activity);
            return;
        }
        if let Err(error) = self.recorder.activity.record(&activity).await {
            tracing::warn!(error = %error, "could not persist request activity");
        }
    }
}

/// Record admitted requests without retaining headers, credentials, or bodies.
pub async fn record(
    State(recorder): State<Arc<ActivityRecorder>>,
    request: Request,
    next: Next,
) -> Response {
    if !PostDispatch::start_if_live(&request) {
        return unavailable("deadline");
    }
    if cma_am_auth::request_audit::active()
        || request
            .extensions()
            .get::<ingress::AuditedPeerHop>()
            .is_some()
    {
        return dispatch(request, next).await;
    }
    if request
        .extensions()
        .get::<ChargedQueuedCancellation>()
        .is_some()
    {
        return next.run(request).await;
    }
    let defer = request
        .extensions()
        .get::<DeferQueuedCancellationActivity>()
        .is_some();
    let method = request.method().clone();
    let matched_route = request
        .extensions()
        .get::<MatchedPath>()
        .map(|path| path.as_str().to_owned());
    let path = matched_route.as_deref().unwrap_or("unknown");
    if matches!(path, "/livez" | "/ready" | "/readyz")
        || path == layer1_public::rest::creation_outcomes::LOOKUP_PATH
        || path == "/api/v1/account/deletion"
    {
        return next.run(request).await;
    }
    let actor = request
        .extensions()
        .get::<AuthenticatedSubject>()
        .map(|subject| subject.0.clone());
    let sampling = recorder.runtime_policy.as_deref().map_or_else(
        || recorder.policy.enabled(),
        |policy| {
            crate::runtime_policy::enabled(
                policy,
                cma_runtime_policy::RuntimeSwitchKey::ActivityReadSampling,
            )
        },
    );
    let pending = PendingActivity {
        sampling,
        recorder,
        method,
        matched_route,
        started: tokio::time::Instant::now(),
        at: layer2_core::now_rfc3339(),
        actor,
    };
    let mut response = dispatch(request, next).await;
    if pending.is_usage_view_probe(&response) {
        return response;
    }
    if defer
        && response
            .extensions()
            .get::<QueuedCancellationNeedsOwner>()
            .is_some()
    {
        response.extensions_mut().insert(pending);
    } else {
        pending.record(response.status()).await;
    }
    response
}

fn classify(method: &Method, path: &str) -> ActivityAction {
    if path.starts_with("/auth/") && path != "/auth/session" {
        return ActivityAction::Authenticate;
    }
    if method == Method::POST
        && matches!(
            path,
            "/api/v1/profile-authoring/repositories/resolve"
                | "/api/v1/admin/usage/metrics/options"
                | layer1_public::responses::v2::CONTROL_RECEIPT_PATH
        )
    {
        return ActivityAction::Read;
    }
    match *method {
        Method::GET | Method::HEAD => ActivityAction::Read,
        Method::POST => ActivityAction::Create,
        Method::PUT | Method::PATCH => ActivityAction::Update,
        Method::DELETE => ActivityAction::Delete,
        _ => ActivityAction::Read,
    }
}

fn outcome(status: StatusCode) -> ActivityOutcome {
    if status.is_success() || status.is_redirection() || status == StatusCode::SWITCHING_PROTOCOLS {
        ActivityOutcome::Succeeded
    } else if status.is_client_error() {
        ActivityOutcome::Refused(status.as_u16().to_string())
    } else {
        ActivityOutcome::Failed(status.as_u16().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generic_http_classification_has_no_resource_vocabulary() {
        assert_eq!(classify(&Method::GET, "/resource"), ActivityAction::Read);
        assert_eq!(classify(&Method::POST, "/resource"), ActivityAction::Create);
        assert_eq!(
            classify(&Method::GET, "/auth/logout"),
            ActivityAction::Authenticate
        );
    }

    #[test]
    fn repository_verification_is_recorded_as_a_read() {
        assert_eq!(
            classify(
                &Method::POST,
                "/api/v1/profile-authoring/repositories/resolve"
            ),
            ActivityAction::Read
        );
        assert_eq!(
            classify(&Method::POST, "/api/v1/admin/usage/metrics/options"),
            ActivityAction::Read
        );
    }

    #[test]
    fn outcomes_keep_stable_status_evidence() {
        assert_eq!(outcome(StatusCode::NO_CONTENT), ActivityOutcome::Succeeded);
        assert_eq!(
            outcome(StatusCode::FORBIDDEN),
            ActivityOutcome::Refused("403".into())
        );
        assert_eq!(
            outcome(StatusCode::BAD_GATEWAY),
            ActivityOutcome::Failed("502".into())
        );
    }
}

#[cfg(test)]
mod audit_contract_tests;
#[cfg(test)]
mod http_tests;

#[cfg(test)]
mod queue_shutdown_tests;
