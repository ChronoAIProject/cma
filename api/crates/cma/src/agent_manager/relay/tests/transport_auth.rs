//! Transport-only fixtures inject a policy; public_access tests exercise real policy.
use super::*;
use layer2_core::resource_access::{
    CallerContext, CredentialContext, CredentialSource, ResourceActor,
};

pub(super) struct TransportPolicy(pub(super) layer2_core::SubjectId);
#[async_trait::async_trait]
impl public_access::PublicAuthorization for TransportPolicy {
    async fn authorize(
        &self,
        request: public_access::PublicRequest<'_>,
    ) -> Result<
        Option<layer2_core::sandbox::agent_filesystem::FileWriteTarget>,
        public_access::PublicRefusal,
    > {
        if request.context.caller.subject == self.0 {
            Ok(None)
        } else {
            Err(StatusCode::UNAUTHORIZED.into())
        }
    }
}

pub(super) async fn test_auth(
    mut request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    if request
        .headers()
        .get("authorization")
        .is_some_and(|value| value == "Bearer synthetic-authorized")
    {
        let subject = layer2_core::SubjectId::new("synthetic-caller");
        request
            .extensions_mut()
            .insert(layer1_public::AuthenticatedSubject(subject.clone()));
        request.extensions_mut().insert(CallerContext {
            credential_source: CredentialSource::Retained,
            caller: layer2_core::Caller::new(
                subject.clone(),
                crate::auth::AuthState::trusted_authorization(),
            ),
            credential: CredentialContext {
                issuer: "fixture".into(),
                subject: subject.clone(),
                credential_id: "transport".into(),
            },
            actor: ResourceActor::Human { subject },
            memberships: Vec::new(),
        });
    }
    next.run(request).await
}

pub(crate) fn install_fixture_policy(relay: &Relay, subject: layer2_core::SubjectId) {
    assert!(relay
        .public_access
        .set(Arc::new(TransportPolicy(subject)))
        .is_ok());
}

pub(crate) fn with_fixture_ingress_audit(router: Router, relay: &Arc<Relay>) -> Router {
    use crate::activity::{
        ingress::{audit, Admission},
        ActivityRecorder,
    };
    use layer2_core::{
        ActivityQuery, ActivityRecord, ActivityService, ActivityStore, Page, StoreError,
    };

    struct AuditStore;
    #[async_trait::async_trait]
    impl ActivityStore for AuditStore {
        async fn append(&self, _: &ActivityRecord) -> Result<(), StoreError> {
            Ok(())
        }

        async fn identify_attempt(&self, _: &ActivityRecord) -> Result<(), StoreError> {
            Ok(())
        }

        async fn finish_attempt(
            &self,
            _: &layer2_core::ActivityId,
            _: &layer2_core::ActivityOutcome,
            _: u16,
        ) -> Result<(), StoreError> {
            Ok(())
        }

        async fn list(&self, _: &ActivityQuery) -> Result<Page<ActivityRecord>, StoreError> {
            Ok(Page::new(Vec::new(), None))
        }
    }

    let recorder = ActivityRecorder::new(ActivityService::new(Arc::new(AuditStore)));
    router.layer(axum::middleware::from_fn_with_state(
        Admission::new(&recorder, Some(relay)),
        audit,
    ))
}

#[path = "poke_contract_tests.rs"]
pub(in crate::agent_manager::relay) mod poke_contracts;
