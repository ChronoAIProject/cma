//! Complete request telemetry using the metadata captured at ingress.
use super::{policy::RequestAuditPolicy, queue::ActivitySink};
use crate::rules::request_activity::{
    first_audit_target, request_action, request_outcome, request_route, request_write,
    retained_activity_action, RequestOutcome,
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

    // formal: core — Adapt the verified route, outcome and destination decision and persist the original captured record once. | rules::request_activity::request_write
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

// formal: core — Classify the exact method and route and apply the retained activity mapping. | rules::request_activity::retained_activity_action
pub fn classify(method: &Method, path: &str, control_receipt_path: &str) -> ActivityAction {
    retained_activity_action(request_action(method.as_str(), path, control_receipt_path))
}

// formal: core — Format the original status retained by the verified outcome rule. | rules::request_activity::request_outcome
pub fn outcome(status: StatusCode) -> ActivityOutcome {
    match request_outcome(status.as_u16()) {
        RequestOutcome::Succeeded => ActivityOutcome::Succeeded,
        RequestOutcome::Refused(code) => ActivityOutcome::Refused(code.to_string()),
        RequestOutcome::Failed(code) => ActivityOutcome::Failed(code.to_string()),
    }
}

/// Attribute an audit attempt to the first recognized resource segment in the matched route.
// formal: core — Split the route and path with str::split, then return the selected identifier. | rules::request_activity::first_audit_target
pub fn matched_target(route: &str, path: &str) -> Option<String> {
    let segments: Vec<_> = route.split('/').zip(path.split('/')).collect();
    first_audit_target(&segments).map(|index| segments[index].1.to_owned())
}
