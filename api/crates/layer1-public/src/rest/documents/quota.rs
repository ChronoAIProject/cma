use super::*;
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
    fn new(snapshot: DocumentQuotaSnapshot, deletion_available: bool) -> Self {
        let mut view = Self {
            state: QuotaState::Disabled,
            max_document_bytes: MAX_DOCUMENT_BYTES,
            deletion_available,
            document_count: None,
            retained_bytes: None,
            retained_objects: None,
            reclaim_state: None,
        };
        match snapshot {
            DocumentQuotaSnapshot::Disabled => {}
            DocumentQuotaSnapshot::NotReady => view.state = QuotaState::NotReady,
            DocumentQuotaSnapshot::Ready {
                usage,
                limits,
                reclaim_state,
            } => {
                view.state = QuotaState::Ready;
                let [count, bytes, objects] = std::array::from_fn(|index| QuotaMeasure {
                    used: usage[index],
                    limit: limits[index],
                });
                view.document_count = Some(count);
                view.retained_bytes = Some(bytes);
                view.retained_objects = Some(objects);
                view.reclaim_state = reclaim_state.map(|state| match state {
                    DocumentReclaimState::Pending => ReclaimState::Pending,
                    DocumentReclaimState::Released => ReclaimState::Released,
                });
            }
        }
        view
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
pub(crate) async fn get(
    State(service): State<Arc<DocumentService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    query: Result<Query<QuotaQuery>, axum::extract::rejection::QueryRejection>,
) -> Result<Json<DocumentQuotaView>, DocumentProblem> {
    let Query(query) = query.map_err(|_| DocumentError::Invalid)?;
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

pub(super) fn limit_reasons(error: DocumentError) -> Vec<LimitReason> {
    match error {
        DocumentError::Capacity => vec![LimitReason::Other],
        DocumentError::SourceTooLarge => vec![LimitReason::DocumentSourceBytes],
        DocumentError::QuotaExceeded(limits) => [
            (limits.document_count, LimitReason::DocumentCount),
            (limits.retained_bytes, LimitReason::RetainedBytes),
            (limits.retained_objects, LimitReason::RetainedObjects),
        ]
        .into_iter()
        .filter_map(|(exceeded, reason)| exceeded.then_some(reason))
        .collect(),
        _ => Vec::new(),
    }
}
