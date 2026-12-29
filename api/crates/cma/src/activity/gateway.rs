//! Authenticate and route the service-only Gateway activity API.
use super::{classify, outcome, ActivityRecorder};
use axum::{
    extract::{DefaultBodyLimit, State},
    http::StatusCode,
    middleware::from_fn_with_state,
    routing::post,
    Extension, Json, Router,
};
use cma_am_auth::auth::VerifiedAuditWriter;
use cma_gateway::activity::audit_writer::ActivityAuditWriter;
use cma_service_auth::request_audit::{Event, PATH};
use layer2_core::SubjectId;
use std::sync::Arc;

pub(crate) fn router(
    principal: SubjectId,
    recorder: &ActivityRecorder,
    auth: Arc<crate::auth::AuthState>,
) -> Router {
    Router::new()
        .route(PATH, post(write))
        .layer(DefaultBodyLimit::max(2048))
        .layer(from_fn_with_state(auth, crate::auth::attach_subject))
        .with_state(Arc::new(ActivityAuditWriter::new(
            principal,
            recorder.activity.clone(),
            classify,
            outcome,
            layer1_public::rest::normalize_request_id,
        )))
}

async fn write(
    State(writer): State<Arc<ActivityAuditWriter>>,
    service: Option<Extension<VerifiedAuditWriter>>,
    Json(event): Json<Event>,
) -> StatusCode {
    writer
        .write(service.as_ref().map(|service| service.subject()), event)
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::activity::ingress::tests::Store;
    use cma_service_auth::request_audit::{Client, Credential, Identity, Scope};
    use layer2_core::{ActivityService, DetailKey};

    #[tokio::test]
    async fn exact_gateway_attempt_replays_and_a_late_outcome_cannot_restore_an_erased_row() {
        let store = Arc::new(Store::default());
        let principal = SubjectId::new("fixture-gateway-machine");
        let writer = ActivityAuditWriter::new(
            principal.clone(),
            ActivityService::new(store.clone()),
            classify,
            outcome,
            layer1_public::rest::normalize_request_id,
        );
        let apply = |event| writer.write(Some(&principal), event);
        let request_id = "00000000-0000-4000-8000-000000000001".to_owned();
        let reserve = |route: &str| Event::Reserve {
            request_id: request_id.clone(),
            method: "POST".into(),
            route: route.to_owned(),
        };
        let identify = |subject: &str| Event::Bind {
            request_id: request_id.clone(),
            identity: Identity {
                subject: subject.to_owned(),
                scope: Scope::Organization,
                organization: Some("fixture-organization".to_owned()),
                credential: Credential::Bearer,
                client: Client::Api,
            },
        };
        let finish = |status| Event::Finish {
            request_id: request_id.clone(),
            status,
        };
        let route = "/v1/channels/{channel_id}/outbound-messages";
        assert_eq!(apply(identify("fixture-user")).await, StatusCode::NOT_FOUND);
        assert_eq!(apply(reserve(route)).await, StatusCode::NO_CONTENT);
        assert_eq!(apply(reserve(route)).await, StatusCode::NO_CONTENT);
        assert_eq!(apply(reserve("/v1/channels")).await, StatusCode::CONFLICT);
        assert_eq!(
            apply(identify("fixture-user")).await,
            StatusCode::NO_CONTENT
        );
        assert_eq!(
            apply(identify("fixture-user")).await,
            StatusCode::NO_CONTENT
        );
        assert_eq!(
            apply(identify("different-user")).await,
            StatusCode::CONFLICT
        );
        assert_eq!(apply(finish(202)).await, StatusCode::NO_CONTENT);
        assert_eq!(apply(finish(202)).await, StatusCode::NO_CONTENT);
        assert_eq!(apply(finish(403)).await, StatusCode::CONFLICT);
        {
            let rows = store.rows.lock().unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].actor, Some(SubjectId::new("fixture-user")));
            assert_eq!(
                rows[0].detail.get(DetailKey::ActorScope),
                Some("organization")
            );
        }
        store.rows.lock().unwrap().clear();
        assert_eq!(apply(finish(202)).await, StatusCode::NOT_FOUND);
        assert!(store.rows.lock().unwrap().is_empty());
    }
}
