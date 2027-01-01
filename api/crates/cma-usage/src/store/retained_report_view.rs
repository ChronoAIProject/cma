//! Select a retained report and report the corresponding refresh action.
use std::future::Future;

use mongodb::bson::{doc, Document};

use crate::{
    on_demand_views::{self, OnDemandPorts},
    pool::DB_DEADLINE,
    report_projection_writer_rules::{projection_scope_allowed, ProjectionScope},
    report_read_rules::{
        report_active_refresh_error, report_enqueue_refresh, report_latest_pointer,
        report_namespace_time, report_retained_candidate, report_retained_route,
        report_view_completion_read, report_view_completion_time, report_view_refresh_plan,
        report_view_selection_result, RetainedCandidate, RetainedEnqueueAction,
        RetainedNamespaceTime, RetainedViewPointer, RetainedViewRoute, ViewRefreshAction,
    },
    report_view_admission::check_view_pointer,
    sandbox_metrics::{
        MetricsError, RefreshState, Report, ReportView, Result, Scope, ViewRefresh, ViewSelection,
    },
    unavailable, ReportingStore, CONTROL,
};

pub trait RetainedViewPorts: OnDemandPorts {
    fn enqueue_retained<'a>(
        &'a self,
        scope: &'a Scope,
        selection: &'a ViewSelection,
        at: u64,
        key: &'a str,
    ) -> impl Future<Output = Result<Report>> + Send + 'a;

    fn note_view_response(&self, state: &'static str);
}

pub struct RetainedViewSettings<'a> {
    pub enabled: bool,
    pub scopes: &'a [ProjectionScope<'a>],
    pub schema_version: i64,
    pub freshness_seconds: u64,
}

// formal: core — Apply the original authority, pointer and refresh decisions around MongoDB reads and admission. | report_read_rules::report_latest_pointer
pub async fn read_latest_view(
    store: &ReportingStore,
    ports: &impl RetainedViewPorts,
    scope: &Scope,
    selection: &ViewSelection,
    at: u64,
    settings: RetainedViewSettings<'_>,
) -> Result<ReportView> {
    let requested = ProjectionScope {
        principal: &scope.principal,
        admin: scope.admin,
        sandbox: selection.query.filters.sandbox_id.as_deref(),
    };
    let allowed = projection_scope_allowed(settings.enabled, settings.scopes, &requested);
    match report_retained_route(settings.enabled, allowed) {
        RetainedViewRoute::Disabled => return Err(MetricsError::ViewDisabled),
        RetainedViewRoute::OnDemand => {
            return on_demand_views::on_demand_view(
                store,
                ports,
                scope,
                selection,
                at,
                settings.freshness_seconds,
            )
            .await;
        }
        RetainedViewRoute::Retained => {}
    }
    ports.check_circuit(at)?;
    let key = selection.key(scope)?;
    let pointer = store
        .collection(CONTROL)
        .find_one(doc! {"_id": &key})
        .max_time(DB_DEADLINE)
        .await
        .map_err(unavailable)?;
    let log_invalid_generated = |document: &Document| {
        document
            .get_i64("generated_at")
            .map_err(unavailable)
            .and_then(|seconds| u64::try_from(seconds).map_err(unavailable))
            .err()
            .unwrap_or(MetricsError::Unavailable)
    };
    let mut ready = None;
    if let Some(pointer) = &pointer {
        check_view_pointer(pointer, settings.schema_version, scope)?;
        let latest = pointer.get("latest_id").map(|value| value.as_str());
        let active = pointer.get("active_id").map(|value| value.as_str());
        let retain_until = pointer.get_i64("latest_retain_until");
        match report_latest_pointer(latest, active, retain_until.as_ref().ok().copied(), at) {
            RetainedViewPointer::InvalidId => return Err(MetricsError::Unavailable),
            RetainedViewPointer::InvalidRetention => {
                return Err(retain_until
                    .err()
                    .map_or(MetricsError::Unavailable, unavailable));
            }
            RetainedViewPointer::Empty => {}
            RetainedViewPointer::Expired => {
                let report = ports.enqueue_retained(scope, selection, at, &key).await?;
                let refresh = pending(report.report_id.clone());
                return Ok(view(selection, report, None, false, refresh));
            }
            RetainedViewPointer::Latest(id) => match store.read_report(scope, id, at).await {
                Ok(report) => {
                    if !matches!(
                        report_retained_candidate(false, &report.status),
                        RetainedCandidate::CheckSelection
                    ) {
                        return Err(MetricsError::Unavailable);
                    }
                    report_view_selection_result(selection.matches(scope, &report))?;
                    let generation = pointer.get_i64("latest_generation").map_err(unavailable)?;
                    let completed = store
                        .retained_namespace(&report)
                        .await?
                        .ok_or(MetricsError::Unavailable)?;
                    let generated = match report_namespace_time(
                        generation,
                        completed.get_i64("generation").ok(),
                        pointer.get_i64("generated_at").ok(),
                        completed.get_i64("generated_at").ok(),
                    ) {
                        RetainedNamespaceTime::Generated(seconds) => seconds,
                        RetainedNamespaceTime::InvalidPointerTime => {
                            return Err(log_invalid_generated(pointer));
                        }
                        RetainedNamespaceTime::GenerationMismatch
                        | RetainedNamespaceTime::TimeMismatch => {
                            return Err(MetricsError::Unavailable);
                        }
                    };
                    ready = Some((report, generated));
                }
                Err(MetricsError::Expired) => {}
                Err(error) => return Err(error),
            },
        }
    }
    let active = pointer
        .as_ref()
        .and_then(|pointer| pointer.get_str("active_id").ok());
    let plan = report_view_refresh_plan(
        ready.as_ref().map(|(_, generated)| *generated),
        at,
        settings.freshness_seconds,
        selection.refresh,
        active,
    );
    let refresh = match plan.action {
        ViewRefreshAction::Enqueue => {
            let observed = ports
                .enqueue_retained(scope, selection, at, &key)
                .await
                .map(|report| report.report_id);
            match report_enqueue_refresh(ready.is_some(), observed)? {
                RetainedEnqueueAction::Pending(report_id) => pending(report_id),
                RetainedEnqueueAction::Defer(seconds) => deferred(seconds),
            }
        }
        ViewRefreshAction::ReadActive(active) => match store.read_report(scope, active, at).await {
            Ok(report) => match report_retained_candidate(true, &report.status) {
                RetainedCandidate::CheckSelection => {
                    report_view_selection_result(selection.matches(scope, &report))?;
                    pending(report.report_id)
                }
                RetainedCandidate::Retry(seconds) => deferred(seconds),
                RetainedCandidate::Refuse => return Err(MetricsError::Unavailable),
            },
            Err(error) => deferred(report_active_refresh_error(error)?),
        },
        ViewRefreshAction::Idle => idle(),
    };
    let (report, generated_at) = match ready {
        Some((report, generated_at)) => (report, Some(generated_at)),
        None => {
            let id = refresh
                .report_id
                .as_deref()
                .ok_or(MetricsError::Unavailable)?;
            (store.read_report(scope, id, at).await?, None)
        }
    };
    let (generated_at, stale, refresh) =
        if report_view_completion_read(&report.status, generated_at) {
            let completed = store
                .retained_namespace(&report)
                .await?
                .ok_or(MetricsError::Unavailable)?;
            let generated = report_view_completion_time(completed.get_i64("generated_at").ok())
                .map_err(|_| log_invalid_generated(&completed))?;
            (Some(generated), false, idle())
        } else {
            (generated_at, plan.stale, refresh)
        };
    let metric = if generated_at.is_none() {
        "pending"
    } else if stale {
        "stale"
    } else {
        "fresh"
    };
    ports.note_view_response(metric);
    Ok(view(selection, report, generated_at, stale, refresh))
}

// formal: no decision — Construct the fixed Pending response around the returned report ID.
fn pending(report_id: String) -> ViewRefresh {
    ViewRefresh {
        state: RefreshState::Pending,
        report_id: Some(report_id),
        retry_after_seconds: 2,
    }
}

// formal: no decision — Construct the fixed Deferred response with the proved retry delay.
fn deferred(retry_after_seconds: u64) -> ViewRefresh {
    ViewRefresh {
        state: RefreshState::Deferred,
        report_id: None,
        retry_after_seconds,
    }
}

// formal: no decision — Construct the fixed Idle response.
fn idle() -> ViewRefresh {
    ViewRefresh {
        state: RefreshState::Idle,
        report_id: None,
        retry_after_seconds: 0,
    }
}

// formal: no decision — Copy the selected report, its metadata and the original request range into the response.
fn view(
    selection: &ViewSelection,
    report: Report,
    generated_at: Option<u64>,
    stale: bool,
    refresh: ViewRefresh,
) -> ReportView {
    ReportView {
        schema_version: 1,
        window: selection.window,
        requested_range: selection.query.range(),
        report,
        generated_at,
        stale,
        refresh,
    }
}
