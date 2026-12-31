use super::*;
use crate::document_read_rules::{
    document_limit_reasons, quota_projection, DocumentLimit, QuotaObservation,
    QuotaState as ProjectedState, ReclaimState as ProjectedReclaim,
};
use axum::extract::Query;
use layer2_core::document_artifacts::{DocumentQuotaSnapshot, DocumentReclaimState};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct QuotaQuery {
    deleted_document_id: Option<String>,
}

#[derive(Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
enum QuotaState {
    Disabled,
    NotReady,
    Ready,
}

#[derive(Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
enum ReclaimState {
    Pending,
    Released,
}

#[derive(Serialize, ToSchema)]
struct QuotaMeasure {
    used: u64,
    limit: u64,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct DocumentQuotaView {
    state: QuotaState,
    max_document_bytes: usize,
    deletion_available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    document_count: Option<QuotaMeasure>,
    #[serde(skip_serializing_if = "Option::is_none")]
    retained_bytes: Option<QuotaMeasure>,
    #[serde(skip_serializing_if = "Option::is_none")]
    retained_objects: Option<QuotaMeasure>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reclaim_state: Option<ReclaimState>,
}

impl DocumentQuotaView {
    // formal: core — Project exact ready quota measures and reclaim state, preserving deletion availability. | document_read_rules::quota_projection
    fn new(snapshot: DocumentQuotaSnapshot, deletion_available: bool) -> Self {
        let snapshot = match snapshot {
            DocumentQuotaSnapshot::Disabled => QuotaObservation::Disabled,
            DocumentQuotaSnapshot::NotReady => QuotaObservation::NotReady,
            DocumentQuotaSnapshot::Ready {
                usage,
                limits,
                reclaim_state,
            } => QuotaObservation::Ready {
                usage,
                limits,
                reclaim: reclaim_state.map(|state| match state {
                    DocumentReclaimState::Pending => ProjectedReclaim::Pending,
                    DocumentReclaimState::Released => ProjectedReclaim::Released,
                }),
            },
        };
        let view = quota_projection(snapshot, deletion_available);
        let [document_count, retained_bytes, retained_objects] = view
            .measures
            .map(|measures| measures.map(|(used, limit)| Some(QuotaMeasure { used, limit })))
            .unwrap_or([None, None, None]);
        Self {
            state: match view.state {
                ProjectedState::Disabled => QuotaState::Disabled,
                ProjectedState::NotReady => QuotaState::NotReady,
                ProjectedState::Ready => QuotaState::Ready,
            },
            max_document_bytes: MAX_DOCUMENT_BYTES,
            deletion_available: view.deletion_available,
            document_count,
            retained_bytes,
            retained_objects,
            reclaim_state: view.reclaim.map(|state| match state {
                ProjectedReclaim::Pending => ReclaimState::Pending,
                ProjectedReclaim::Released => ReclaimState::Released,
            }),
        }
    }
}

/// Quota charged to the authenticated account. An optional deleted document
/// must belong to that account for its reclaim state to be returned.
#[utoipa::path(get, path="/api/v1/documents/quota", tag="documents",
    params(("deleted_document_id"=Option<String>, Query)),
    responses(
        (status=200, body=DocumentQuotaView),
        (status=400, body=super::super::ProblemDocument),
        (status=401, body=super::super::ProblemDocument),
        (status=403, body=super::super::ProblemDocument),
        (status=404, body=super::super::ProblemDocument),
        (status=503, body=super::super::ProblemDocument)
    )
)]
// formal: core — Admit the exact decoded deleted document query, then project the returned quota. | document_read_rules::document_observation
pub(crate) async fn get(
    State(service): State<Arc<DocumentService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    query: Result<Query<QuotaQuery>, axum::extract::rejection::QueryRejection>,
) -> Result<Json<DocumentQuotaView>, DocumentProblem> {
    let Query(query) = decoded_query(query)?;
    let (snapshot, deletion_available) = service
        .quota(&caller, query.deleted_document_id.as_deref())
        .await?;
    Ok(Json(DocumentQuotaView::new(snapshot, deletion_available)))
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(super) enum LimitReason {
    DocumentCount,
    RetainedBytes,
    RetainedObjects,
    DocumentSourceBytes,
    Other,
}

#[allow(dead_code)]
#[derive(ToSchema)]
pub(crate) struct DocumentLimitProblem {
    #[serde(flatten)]
    problem: super::super::ProblemDocument,
    limit_reasons: Option<Vec<LimitReason>>,
}

// formal: core — Serialize only the checked quota limit tags in their original order. | document_read_rules::document_limit_reasons
pub(super) fn limit_reasons(error: DocumentRefusal) -> Vec<LimitReason> {
    document_limit_reasons(error)
        .into_iter()
        .flatten()
        .map(|reason| match reason {
            DocumentLimit::DocumentCount => LimitReason::DocumentCount,
            DocumentLimit::RetainedBytes => LimitReason::RetainedBytes,
            DocumentLimit::RetainedObjects => LimitReason::RetainedObjects,
            DocumentLimit::DocumentSourceBytes => LimitReason::DocumentSourceBytes,
            DocumentLimit::Other => LimitReason::Other,
        })
        .collect()
}
