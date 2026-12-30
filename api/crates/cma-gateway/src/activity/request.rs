//! Complete request telemetry using the metadata captured at ingress.
use super::{policy::RequestAuditPolicy, queue::ActivitySink};
use crate::rules::request_activity::{
    audit_target_prefix, audit_target_value, request_action, request_outcome, request_route,
    request_write, RequestAction, RequestOutcome,
};
pub use crate::rules::request_activity::{request_excluded, usage_view_probe};
use axum::http::{Method, StatusCode};
use layer2_core::{
    ActivityAction, ActivityOutcome, ActivityRecord, ActivityService, ActivityTarget, DetailKey,
    SubjectId,
};
use tokio::time::Instant;

#[derive(Clone)]
pub struct PendingRequestActivity {
    method: Method,
    matched_route: Option<String>,
    started: Instant,
    at: String,
    actor: Option<SubjectId>,
    sampling: bool,
}

impl PendingRequestActivity {
    // formal: no decision — Carry the captured HTTP request metadata and event time.
    pub fn new(
        method: Method,
        matched_route: Option<String>,
        started: Instant,
        at: String,
        actor: Option<SubjectId>,
        sampling: bool,
    ) -> Self {
        Self {
            method,
            matched_route,
            started,
            at,
            actor,
            sampling,
        }
    }

    // formal: no decision — Borrow the captured request method.
    pub fn method(&self) -> &Method {
        &self.method
    }

    // formal: no decision — Borrow the captured optional route template.
    pub fn matched_route(&self) -> Option<&str> {
        self.matched_route.as_deref()
    }

    /// Return the sampling setting captured before the request was dispatched.
    // formal: no decision — Return the captured sampling flag.
    pub fn sampling_enabled(&self) -> bool {
        self.sampling
    }

    // Proof open — Prove the default route, detail plan and persistence selection around ActivityRecord, the queue and async ActivityService.
    pub async fn record(
        self,
        status: StatusCode,
        control_receipt_path: &str,
        service: &ActivityService,
        sink: Option<&dyn ActivitySink>,
    ) {
        let elapsed = self.started.elapsed();
        let route = request_route(self.matched_route.as_deref());
        let action = classify(&self.method, route, control_receipt_path);
        let mut activity = ActivityRecord::new(action, outcome(status))
            .on(ActivityTarget::Resource(route.to_owned()));
        activity.at = self.at;
        activity.actor = self.actor;
        let retained = RequestAuditPolicy::new(self.sampling).retain(
            &self.method,
            self.matched_route.as_deref(),
            status,
            &activity,
        );
        let Some(plan) = request_write(retained, sink, self.method.as_str()) else {
            return;
        };
        if plan.details {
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
        if let Some(sink) = plan.sink {
            sink.try_enqueue(activity);
            return;
        }
        if let Err(error) = service.record(&activity).await {
            tracing::warn!(error = %error, "could not persist request activity");
        }
    }
}

// Proof open — Prove exact axum Method projection and the mapping to the external ActivityAction.
pub fn classify(method: &Method, path: &str, control_receipt_path: &str) -> ActivityAction {
    match request_action(method.as_str(), path, control_receipt_path) {
        RequestAction::Authenticate => ActivityAction::Authenticate,
        RequestAction::Read => ActivityAction::Read,
        RequestAction::Create => ActivityAction::Create,
        RequestAction::Update => ActivityAction::Update,
        RequestAction::Delete => ActivityAction::Delete,
    }
}

// Proof open — Prove exact axum StatusCode projection, including decimal strings in external ActivityOutcome.
pub fn outcome(status: StatusCode) -> ActivityOutcome {
    let code = status.as_u16();
    match request_outcome(code) {
        RequestOutcome::Succeeded => ActivityOutcome::Succeeded,
        RequestOutcome::Refused => ActivityOutcome::Refused(code.to_string()),
        RequestOutcome::Failed => ActivityOutcome::Failed(code.to_string()),
    }
}

/// Attribute an audit attempt to the first recognized resource segment in the matched route.
// Proof open — Prove the first valid pair across str::split, Iterator::zip and string ownership.
pub fn matched_target(route: &str, path: &str) -> Option<String> {
    let mut parent = "";
    for (parameter, value) in route.split('/').zip(path.split('/')) {
        if let Some(prefix) = audit_target_prefix(parent, parameter) {
            if audit_target_value(value.as_bytes(), &prefix) {
                return Some(value.to_owned());
            }
        }
        parent = parameter;
    }
    None
}
