use std::sync::Arc;

use crate::{
    agent_manager::AgentManager, auth::session_routes::BindingDiagnosticsAvailable,
    binding_diagnostics::BindingDiagnostics, config::Config, sandbox::SandboxLifecycleComposition,
    store::MongoStores,
};
use layer1_public::rest::admin::AdminState;

pub(super) fn compose(
    config: &Config,
    manager: &Option<Arc<AgentManager>>,
    stores: &MongoStores,
    lifecycle: &SandboxLifecycleComposition,
    admin: AdminState,
) -> Result<(AdminState, Option<Arc<BindingDiagnostics>>), String> {
    let Some(manager) = manager else {
        return Ok((admin, None));
    };
    let diagnostics = BindingDiagnostics::new(
        manager.clone(),
        stores.sandbox_model.clone(),
        lifecycle.binding_diagnostics(),
        config
            .auth_encryption_key
            .binding_diagnostics_key(&config.deployment_id),
    )?;
    let service =
        layer2_core::binding_diagnostics::BindingDiagnosticsService::new(diagnostics.clone());
    Ok((
        admin.with_binding_diagnostics(Arc::new(service)),
        Some(diagnostics),
    ))
}

pub(super) fn router(
    diagnostics: Option<Arc<BindingDiagnostics>>,
    router: axum::Router,
) -> axum::Router {
    match diagnostics {
        Some(diagnostics) => router
            .layer(axum::Extension(BindingDiagnosticsAvailable))
            .merge(diagnostics.router()),
        None => router,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::{to_bytes, Body},
        http::{Request, StatusCode},
        Extension,
    };
    use layer1_public::AuthenticatedSubject;
    use layer2_core::{Authorization, Capability, SubjectId};
    use tower::ServiceExt;

    #[tokio::test]
    async fn binding_diagnostics_route_and_session_advertisement_follow_composition() {
        for membership in [false, true] {
            let auth = crate::auth::AuthState::in_memory(
                crate::auth::AuthMode::Trusted {
                    subject: "operator".into(),
                },
                None,
            );
            let app = router(
                membership.then(crate::binding_diagnostics::tests::empty_member_diagnostics),
                crate::auth::router(auth)
                    .layer(Extension(AuthenticatedSubject(SubjectId::new("operator"))))
                    .layer(Extension(Authorization::new([
                        Capability::ReadAllSandboxes,
                    ]))),
            );
            let session = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri("/auth/session")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(session.status(), StatusCode::OK);
            let body = to_bytes(session.into_body(), 16_384).await.unwrap();
            let session: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(
                session.get("binding_diagnostics"),
                membership.then_some(&serde_json::Value::Bool(true)),
            );

            let peer = app
                .oneshot(
                    Request::builder()
                        .uri(crate::binding_diagnostics::PATH)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                peer.status(),
                if membership {
                    StatusCode::FORBIDDEN
                } else {
                    StatusCode::NOT_FOUND
                }
            );
        }
    }
}
