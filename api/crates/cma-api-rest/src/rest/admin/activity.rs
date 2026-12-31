//! Authorized Activity list response and name enrichment.
use super::*;
use crate::admin_access_rules::{
    actor_search, audit_actor_authority, audit_cursor_position, audit_list_plan, AuditListView,
};
use layer2_core::{
    ActivityAction, ActivityChannel, ActivityDetail, ActivityQuery, ActivityRecord, ActivityResult,
    ActivityRetention, ActivityTarget, DetailKey, DEFAULT_ACTIVITY_LIMIT,
};
use sha2::{Digest, Sha256};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ActivityParams {
    actor: Option<String>,
    action: Option<ActivityAction>,
    result: Option<ActivityResult>,
    channel: Option<ActivityChannel>,
    recorded_from: Option<String>,
    recorded_before: Option<String>,
    exclude_successful_reads: Option<bool>,
    limit: Option<u32>,
    cursor: Option<String>,
    view: Option<ListView>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ListView {
    Summary,
    Requests,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct ActivityView {
    id: String,
    /// Event time reported by the activity producer.
    at: String,
    /// Stored time used for filtering and ordering. Older responses may omit it.
    #[schema(format = DateTime)]
    #[serde(skip_serializing_if = "Option::is_none")]
    recorded_at: Option<String>,
    actor: Option<String>,
    #[schema(value_type = String)]
    action: ActivityAction,
    #[schema(value_type = Object)]
    outcome: layer2_core::ActivityOutcome,
    #[serde(flatten)]
    request: ActivityRequestView,
    #[serde(flatten)]
    context: Option<ActivityContextView>,
}

#[derive(Debug, Default, Serialize, ToSchema)]
struct ActivityContextView {
    actor_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    actor_reference: Option<String>,
    target_name: Option<String>,
    #[schema(value_type = Option<Object>)]
    target: Option<ActivityTarget>,
    #[schema(value_type = Object)]
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<layer2_core::ActivityDetail>,
}

#[derive(Debug, Serialize, ToSchema)]
struct ActivityRequestView {
    #[serde(skip_serializing_if = "Option::is_none")]
    channel: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    request_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    method: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    route: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    credential_kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    actor_scope: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    http_status: Option<u16>,
    /// Time until the response was produced, excluding its body transfer.
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_ms: Option<u64>,
}

impl From<&ActivityDetail> for ActivityRequestView {
    fn from(detail: &ActivityDetail) -> Self {
        let read = |key| detail.get(key).map(str::to_owned);
        Self {
            channel: read(DetailKey::ActivityChannel),
            request_id: read(DetailKey::RequestId),
            method: read(DetailKey::RequestMethod),
            route: read(DetailKey::RequestRoute),
            credential_kind: read(DetailKey::CredentialKind),
            actor_scope: read(DetailKey::ActorScope),
            http_status: detail
                .get(DetailKey::HttpStatus)
                .and_then(|status| status.parse().ok()),
            duration_ms: detail
                .get(DetailKey::DurationMs)
                .and_then(|duration| duration.parse().ok()),
        }
    }
}

impl From<ActivityRecord> for ActivityView {
    fn from(record: ActivityRecord) -> Self {
        Self {
            id: record.id.0,
            at: record.at,
            recorded_at: record.recorded_at,
            actor: record.actor.map(|actor| actor.0),
            action: record.action,
            outcome: record.outcome,
            request: ActivityRequestView::from(&record.detail),
            context: Some(ActivityContextView {
                target: record.target,
                detail: Some(record.detail),
                ..Default::default()
            }),
        }
    }
}

impl From<layer2_core::ActivitySummary> for ActivityView {
    fn from(record: layer2_core::ActivitySummary) -> Self {
        Self {
            id: record.id.0,
            at: record.at,
            recorded_at: record.recorded_at,
            actor: record.actor.map(|actor| actor.0),
            action: record.action,
            outcome: record.outcome,
            request: ActivityRequestView::from(&record.detail),
            context: Some(ActivityContextView {
                target: record.target,
                ..Default::default()
            }),
        }
    }
}

impl ActivityView {
    // formal: core — Convert Activity fields and apply the proved request projection. | activity_request::scrub_request_activity
    fn restrict_to_request(&mut self, actor: Option<&SubjectId>) -> Result<(), CollectionProblem> {
        use crate::{
            publish_activity_fields, scrub_request_activity, OutcomeCodeEdit, RequestActivity,
            RequestActivityPlan,
        };

        let code = match &mut self.outcome {
            layer2_core::ActivityOutcome::Succeeded => None,
            layer2_core::ActivityOutcome::Failed(code)
            | layer2_core::ActivityOutcome::Refused(code) => Some(code),
        };
        let plan = scrub_request_activity(
            RequestActivity {
                actor: self.actor.as_deref(),
                expected_actor: actor.map(SubjectId::as_str),
                method: self.request.method.as_deref(),
                route: self.request.route.as_deref().map(str::as_bytes),
                channel: self.request.channel.as_deref(),
                status: self.request.http_status,
                outcome_code: code.as_deref().map(String::as_str),
                unconfirmed_code: layer2_core::ACTIVITY_OUTCOME_UNCONFIRMED,
            },
            &mut self.context,
            &mut self.request.request_id,
            &mut self.request.actor_scope,
            &mut self.request.credential_kind,
        );
        let RequestActivityPlan::ScrubAndPublish {
            keep_route,
            keep_channel,
            status,
            outcome,
        } = plan
        else {
            return Err(CollectionProblem::Unavailable);
        };
        publish_activity_fields(
            &mut self.request.route,
            &mut self.request.channel,
            &mut self.request.http_status,
            (!keep_route).then(|| "unknown".into()),
            keep_route,
            keep_channel,
            status,
        );
        if let Some(code) = code {
            match outcome {
                OutcomeCodeEdit::Keep => {}
                OutcomeCodeEdit::Unconfirmed => {
                    *code = layer2_core::ACTIVITY_OUTCOME_UNCONFIRMED.to_owned();
                }
                OutcomeCodeEdit::Status(status) => *code = status.to_string(),
            }
        }
        Ok(())
    }
}

pub(super) fn actor_reference(actor: &str) -> String {
    let mut digest = Sha256::new();
    digest.update(b"cma:operator-activity:actor:v1\0");
    digest.update(actor.as_bytes());
    let digest = format!("{:x}", digest.finalize());
    format!("actor-{}", &digest[..16])
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct ActivityPageView {
    items: Vec<ActivityView>,
    next: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    coverage: Option<ActivityCoverageView>,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct ActivityCoverageView {
    /// Coverage of recorded requests is currently unknown.
    #[schema(example = "unknown")]
    status: &'static str,
    #[schema(example = "request_audit")]
    scope: &'static str,
    /// Configured window in days, independent of the effective storage TTL.
    retention_days: u32,
    /// Policy boundary computed at read time on the recorded-time axis.
    #[schema(format = DateTime)]
    policy_retained_from: String,
    /// Whether effective storage retention has been verified for this response.
    effective_retention_verified: bool,
    gaps: Vec<&'static str>,
}

impl From<ActivityRetention> for ActivityCoverageView {
    fn from(retention: ActivityRetention) -> Self {
        let mut gaps = vec!["legacy_unknown"];
        if retention.includes_older_history {
            gaps.push("retention_boundary");
        }
        Self {
            status: "unknown",
            scope: "request_audit",
            retention_days: retention.days,
            policy_retained_from: retention.policy_retained_from,
            // Startup index observations do not certify the current TTL.
            effective_retention_verified: false,
            gaps,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ActorSearch {
    q: String,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct ActivityActorView {
    subject: String,
    display_name: Option<String>,
}

#[utoipa::path(
    get,
    path = "/api/v1/admin/activity/actors",
    tag = "administration",
    params(("q" = String, Query, description = "Literal display name or subject search")),
    responses(
        (status = 200, body = [ActivityActorView]),
        (status = 400, body = crate::rest::ProblemDocument),
        (status = 401, body = crate::rest::ProblemDocument),
        (status = 403, body = crate::rest::ProblemDocument),
        (status = 503, body = crate::rest::ProblemDocument)
    )
)]
// formal: core — Apply both capabilities before validating the bounded actor search. | admin_access_rules::audit_actor_authority
pub(crate) async fn activity_actors(
    State(state): State<Arc<AdminState>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    params: Result<Query<ActorSearch>, axum::extract::rejection::QueryRejection>,
) -> Result<Json<Vec<ActivityActorView>>, CollectionProblem> {
    audit_actor_authority(
        caller.require(Capability::ReadActivityLog),
        caller.require(Capability::ReadUserDirectory),
    )?;
    let Query(params) = params.map_err(|_| CollectionProblem::InvalidRequest)?;
    let text = params.q.trim();
    if !actor_search(text) {
        return Err(CollectionProblem::InvalidRequest);
    }
    let query = layer2_core::DirectoryQuery {
        page: layer2_core::PageRequest::new(20, None)?,
        text: Some(text.to_owned()),
    };
    let users = state.users.as_ref().ok_or(CollectionProblem::Unavailable)?;
    let page = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        users.list(&caller, &query),
    )
    .await
    .map_err(|_| CollectionProblem::Unavailable)??;
    Ok(Json(
        page.items
            .into_iter()
            .take(20)
            .map(|user| ActivityActorView {
                subject: user.identity.subject.0,
                display_name: user.identity.display_name,
            })
            .collect(),
    ))
}

#[utoipa::path(
    get,
    path = "/api/v1/admin/activity",
    tag = "administration",
    params(
        ("actor" = Option<String>, Query),
        ("action" = Option<String>, Query),
        ("result" = Option<String>, Query, description = "succeeded, refused or failed"),
        ("channel" = Option<String>, Query),
        ("recorded_from" = Option<String>, Query, description = "Inclusive RFC 3339 start on the recorded time"),
        ("recorded_before" = Option<String>, Query, description = "Exclusive RFC 3339 end on the recorded time"),
        ("exclude_successful_reads" = Option<bool>, Query, description = "Omit successful read, list and gateway record read events before pagination"),
        ("limit" = Option<u32>, Query),
        ("cursor" = Option<String>, Query),
        ("view" = Option<String>, Query, description = "requests requires an exact actor and returns only request metadata. summary omits undisplayed audit detail. Omit for full records.")
    ),
    responses(
        (status = 200, body = ActivityPageView, description = "Activity ordered by recorded_at descending, then record ID descending"),
        (status = 400, body = crate::rest::ProblemDocument),
        (status = 401, body = crate::rest::ProblemDocument),
        (status = 403, body = crate::rest::ProblemDocument),
        (status = 503, body = crate::rest::ProblemDocument)
    )
)]
// formal: core — Select exact full, summary or request-only exposure and apply the corresponding cursor and redaction rules. | admin_access_rules::audit_list_plan
pub(crate) async fn activity(
    State(state): State<Arc<AdminState>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    params: Result<Query<ActivityParams>, axum::extract::rejection::QueryRejection>,
) -> Result<
    (
        [(axum::http::HeaderName, &'static str); 1],
        Json<ActivityPageView>,
    ),
    CollectionProblem,
> {
    caller.require(layer2_core::Capability::ReadActivityLog)?;
    let params = params.map_err(|_| CollectionProblem::InvalidRequest)?.0;
    let (summary, requests_only) = audit_list_plan(match params.view {
        None => AuditListView::Full,
        Some(ListView::Summary) => AuditListView::Summary,
        Some(ListView::Requests) => AuditListView::Requests,
    });
    let mut query = ActivityQuery {
        actor: params.actor.map(SubjectId),
        action: params.action,
        result: params.result,
        channel: params.channel,
        recorded_from: params.recorded_from,
        recorded_before: params.recorded_before,
        exclude_successful_reads: params.exclude_successful_reads.unwrap_or_default(),
        requests_only,
        limit: params.limit.unwrap_or(DEFAULT_ACTIVITY_LIMIT),
        cursor: None,
    };
    let filter = activity_filter_id(&query)?;
    query.cursor = params
        .cursor
        .map(|cursor| activity_cursor(&query, &filter, cursor))
        .transpose()?;
    let mut page: layer2_core::ActivityPage<ActivityView> = if summary {
        state
            .activity
            .list_summaries(&caller, &query)
            .await?
            .map(Into::into)
    } else {
        state.activity.list(&caller, &query).await?.map(Into::into)
    };
    if query.requests_only {
        for view in &mut page.items {
            view.restrict_to_request(query.actor.as_ref())?;
        }
    } else {
        enrich_names(&state, &mut page.items).await;
    }
    Ok((
        [(axum::http::header::CACHE_CONTROL, "private, no-store")],
        Json(ActivityPageView {
            items: page.items,
            next: page
                .next_cursor
                .map(|cursor| format!("v2:{filter}:{cursor}")),
            coverage: page.retention.map(Into::into),
        }),
    ))
}

async fn enrich_names(state: &AdminState, rows: &mut [ActivityView]) {
    let mut subjects: Vec<_> = rows
        .iter()
        .filter_map(|row| row.actor.clone().map(SubjectId))
        .collect();
    subjects.extend(
        rows.iter()
            .filter_map(|row| match &row.context.as_ref()?.target {
                Some(ActivityTarget::Subject(subject)) => Some(subject.clone()),
                _ => None,
            }),
    );
    subjects.sort_by(|a, b| a.0.cmp(&b.0));
    subjects.dedup();
    let mut names = std::collections::BTreeMap::new();
    for batch in subjects.chunks(200) {
        names.extend(crate::rest::public_names::resolve(&state.users, batch).await);
    }
    for row in rows {
        if let Some(context) = &mut row.context {
            context.actor_reference = row.actor.as_deref().map(actor_reference);
            context.actor_name = row
                .actor
                .as_ref()
                .and_then(|actor| names.get(actor))
                .cloned();
            context.target_name = match &context.target {
                Some(ActivityTarget::Subject(subject)) => names.get(&subject.0).cloned(),
                _ => None,
            };
        }
    }
}

// formal: core — Keep every non-pagination filter in the original cursor fingerprint. | audit_filter_rules::audit_filter_query
fn activity_filter_id(query: &ActivityQuery) -> Result<String, CollectionProblem> {
    let key = crate::audit_filter_rules::audit_filter_query(query.clone());
    let filter = serde_json::to_vec(&key).map_err(|_| CollectionProblem::Unavailable)?;
    Ok(format!("{:x}", Sha256::digest(filter)))
}

// formal: core — Bind a versioned cursor to its exact filter and preserve the original legacy cursor gate. | admin_access_rules::audit_cursor_position
fn activity_cursor(
    query: &ActivityQuery,
    filter: &str,
    cursor: String,
) -> Result<String, CollectionProblem> {
    let start = audit_cursor_position(
        cursor.as_bytes(),
        filter.as_bytes(),
        query.requests_only,
        query.channel.is_some(),
        query.result.is_some(),
        query.recorded_from.is_some(),
        query.recorded_before.is_some(),
    )
    .ok_or(CollectionProblem::InvalidRequest)?;
    Ok(cursor[start..].to_owned())
}

#[cfg(test)]
mod cursor_tests {
    use super::*;

    #[test]
    fn activity_openapi_describes_optional_recorded_time_for_both_views() {
        let api = serde_json::to_value(crate::rest::openapi::document()).unwrap();
        let schemas = &api["components"]["schemas"];
        let item = schemas["ActivityView"]["allOf"]
            .as_array()
            .unwrap()
            .iter()
            .find(|part| part["properties"].get("recorded_at").is_some())
            .expect("ActivityView includes its recorded time property");
        let required = item["required"].as_array().unwrap();
        assert!(!required.iter().any(|field| field == "recorded_at"));
        assert_eq!(item["properties"]["recorded_at"]["format"], "date-time");
        assert_eq!(
            schemas["ActivityPageView"]["properties"]["items"]["items"]["$ref"],
            "#/components/schemas/ActivityView"
        );
        let request = &api["paths"]["/api/v1/admin/activity"]["get"];
        assert_eq!(
            request["responses"]["200"]["content"]["application/json"]["schema"]["$ref"],
            "#/components/schemas/ActivityPageView"
        );
        assert!(request["responses"]["200"]["description"]
            .as_str()
            .unwrap()
            .contains("record ID descending"));
    }

    #[test]
    fn activity_openapi_describes_optional_coverage_separately_from_rows() {
        let api = serde_json::to_value(crate::rest::openapi::document()).unwrap();
        let schemas = &api["components"]["schemas"];
        let page = &schemas["ActivityPageView"];
        assert!(!page["required"]
            .as_array()
            .unwrap()
            .iter()
            .any(|field| field == "coverage"));
        assert!(page["properties"]["coverage"]
            .to_string()
            .contains("ActivityCoverageView"));
        let coverage = &schemas["ActivityCoverageView"]["properties"];
        assert_eq!(coverage["policy_retained_from"]["format"], "date-time");
        assert_eq!(coverage["effective_retention_verified"]["type"], "boolean");
    }

    #[test]
    fn activity_request_cursor_is_bound_to_actor_and_view() {
        let query = ActivityQuery {
            actor: Some(SubjectId::new("fixture")),
            requests_only: true,
            ..Default::default()
        };
        let filter = activity_filter_id(&query).ok().unwrap();
        let cursor = format!("v2:{filter}:123:act_fixture");
        assert!(activity_cursor(&query, &filter, cursor.clone()).is_ok());
        assert!(activity_cursor(&query, &filter, "123:act_fixture".into()).is_err());
        let regular = ActivityQuery {
            requests_only: false,
            ..query.clone()
        };
        let old_filter = activity_filter_id(&regular).ok().unwrap();
        assert!(activity_cursor(&regular, &old_filter, "123:act_fixture".into()).is_ok());
        assert!(activity_cursor(&regular, &old_filter, cursor.clone()).is_err());
        assert!(!serde_json::to_string(&regular)
            .unwrap()
            .contains("requests_only"));
        let another = ActivityQuery {
            actor: Some(SubjectId::new("other")),
            ..query
        };
        let other_filter = activity_filter_id(&another).ok().unwrap();
        assert!(activity_cursor(&another, &other_filter, cursor).is_err());
    }

    #[test]
    fn activity_page_cursor_binds_actor_channel_result_and_time_without_binding_limit() {
        let query = ActivityQuery {
            actor: Some(SubjectId::new("fixture")),
            channel: Some(ActivityChannel::Web),
            result: Some(ActivityResult::Refused),
            recorded_from: Some("2026-01-01T00:00:00Z".into()),
            ..Default::default()
        };
        let filter = activity_filter_id(&query).ok().unwrap();
        let cursor = format!("v2:{filter}:123:act_fixture");
        assert_eq!(
            activity_cursor(&query, &filter, cursor.clone())
                .ok()
                .unwrap(),
            "123:act_fixture"
        );
        assert!(activity_cursor(&query, &filter, "123:act_fixture".into()).is_err());
        let another_channel = ActivityQuery {
            channel: Some(ActivityChannel::Api),
            ..query.clone()
        };
        let another_filter = activity_filter_id(&another_channel).ok().unwrap();
        assert!(activity_cursor(&another_channel, &another_filter, cursor).is_err());
        let different_limit = ActivityQuery { limit: 2, ..query };
        assert_eq!(activity_filter_id(&different_limit).ok().unwrap(), filter);
    }
}
