//! Attach the process readback identity to the service's existing runtime reader.

use std::{sync::Arc, time::Instant};

use cma_effective_config::{readback::ReadbackProcess, SnapshotReader};
use cma_runtime_policy::{RuntimePolicyReader, Scope};
use layer1_public::rest::admin::effective_config::{self, RuntimeReadback};

#[derive(Clone)]
pub(crate) struct Projection {
    startup: Arc<dyn SnapshotReader>,
    process: Option<ReadbackProcess>,
}

impl Projection {
    pub(crate) fn new(startup: Arc<dyn SnapshotReader>, enabled: bool, started: Instant) -> Self {
        Self {
            startup,
            process: enabled.then(|| ReadbackProcess::new(Scope::AgentManager, started)),
        }
    }

    pub(crate) fn router(&self, policy: Option<Arc<dyn RuntimePolicyReader>>) -> axum::Router {
        match self.process.clone() {
            Some(process) => effective_config::router_with_readback(
                self.startup.clone(),
                RuntimeReadback::new(process, policy),
            ),
            None => effective_config::router(self.startup.clone()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::{to_bytes, Body},
        http::{Request, StatusCode},
    };
    use cma_effective_config::{
        Mode, Recorder, Registry, Service, StartupMetadata, StartupSnapshotCell,
    };
    use layer1_public::auth::{AuthenticatedSubject, EffectiveConfigRead};
    use layer2_core::SubjectId;
    use tower::ServiceExt;

    struct UnexpectedCapture;

    impl RuntimePolicyReader for UnexpectedCapture {
        fn for_operation(&self, _: Instant) -> cma_runtime_policy::OperationPolicy {
            panic!("disabled readback must not capture a runtime policy")
        }
    }

    #[tokio::test]
    async fn disabled_projection_preserves_the_startup_bytes() {
        let startup = Arc::new(StartupSnapshotCell::new());
        let snapshot = startup
            .install(
                Recorder::new(Registry::new(Service::AgentManager, &[]), Mode::BackendFree)
                    .freeze(StartupMetadata::current("development").unwrap())
                    .unwrap(),
            )
            .unwrap();
        let response = Projection::new(startup, false, Instant::now())
            .router(Some(Arc::new(UnexpectedCapture)))
            .oneshot(request())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            &to_bytes(response.into_body(), 256 * 1024).await.unwrap()[..],
            snapshot.bytes()
        );
    }

    #[tokio::test]
    async fn cloned_projection_keeps_incarnation_and_uses_the_supplied_cell() {
        use cma_runtime_policy::{
            RegistryV1, Revision, RuntimeSwitchKey, SnapshotCell, SnapshotVersion,
            ValidatedSnapshot,
        };
        let startup = Arc::new(StartupSnapshotCell::new());
        startup
            .install(
                Recorder::new(Registry::new(Service::AgentManager, &[]), Mode::BackendFree)
                    .freeze(StartupMetadata::current("development").unwrap())
                    .unwrap(),
            )
            .unwrap();
        let policy = Arc::new(SnapshotCell::platform(Scope::AgentManager));
        let projection = Projection::new(startup, true, Instant::now());
        let mut previous = None;
        let epoch = uuid::Uuid::new_v4();
        for revision in [1, 2] {
            let mut values = RegistryV1::defaults(Scope::AgentManager);
            values.insert(RuntimeSwitchKey::SilentSignIn, revision == 2);
            policy
                .install(
                    ValidatedSnapshot::from_effective(
                        SnapshotVersion::v1(epoch, Revision::new(revision).unwrap()),
                        Scope::AgentManager,
                        values,
                    )
                    .unwrap(),
                    Instant::now(),
                    std::time::Duration::ZERO,
                )
                .unwrap();
            let response = projection
                .clone()
                .router(Some(policy.clone()))
                .oneshot(request())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let snapshot: serde_json::Value =
                serde_json::from_slice(&to_bytes(response.into_body(), 256 * 1024).await.unwrap())
                    .unwrap();
            let readback = &snapshot["readback_v1"];
            assert_eq!(
                readback["runtime"]["version"]["revision"],
                revision.to_string()
            );
            if let Some(previous) = previous.replace(readback["process_instance"].clone()) {
                assert_eq!(readback["process_instance"], previous);
            }
        }
    }

    fn request() -> Request<Body> {
        let subject = SubjectId::new("fixture-owner");
        let mut request = Request::builder()
            .uri(effective_config::PATH)
            .body(Body::empty())
            .unwrap();
        request
            .extensions_mut()
            .insert(AuthenticatedSubject(subject.clone()));
        request
            .extensions_mut()
            .insert(EffectiveConfigRead::for_verified_subject(subject));
        request
    }
}
