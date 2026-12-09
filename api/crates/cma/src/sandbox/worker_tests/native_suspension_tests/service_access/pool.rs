use super::super::super::*;
use crate::auth::persistence::SecretValue;
use crate::sandbox::credential::OwnerTokenSource;
use crate::store::MongoSandboxStore;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use layer3_adapter::agent_sandbox::{
    NativePoolBinding, NativePoolClaim, NativePoolClaimRequest, NativePoolCleanup,
    NativePoolConfiguration, NativePoolControl, NativePoolHomeOrigin, NativePoolMember,
    NativePoolSpec, NativePoolStatus,
};
use layer3_adapter::{
    HomeVolumeAttachment, HomeVolumeReceipt, HomeVolumeRequest, HomeVolumeScope, HomeVolumeStore,
};

#[derive(Default)]
struct ScopeIssuerState {
    mints: AtomicUsize,
    revoked: Mutex<Vec<String>>,
}

pub(super) struct ScopeOwnerTokens;

#[async_trait::async_trait]
impl OwnerTokenSource for ScopeOwnerTokens {
    async fn token_for(&self, _: &SubjectId) -> Result<Option<SecretValue>, String> {
        Ok(Some(SecretValue::new("fixture-owner-token".into())))
    }
}

async fn scope_services() -> Json<serde_json::Value> {
    Json(serde_json::json!([
        {"id": "svc-baseline-model", "slug": "baseline-model", "name": "Baseline Model", "is_active": true},
        {"id": "svc-chrono-llm", "slug": "chrono-llm-public", "name": "Chrono LLM", "is_active": true},
        {"id": "svc-profile", "slug": "profile-service", "name": "Profile Service", "is_active": true},
        {"id": "svc-baseline", "slug": "baseline", "name": "Baseline", "is_active": true},
        {"id": "svc-github", "slug": "api-github", "name": "GitHub", "is_active": true},
        {"id": "svc-linear", "slug": "api-linear", "name": "Linear", "is_active": true},
        {"id": "svc-calendar", "slug": "calendar", "name": "Calendar", "is_active": true},
    ]))
}

async fn scope_plan(Json(body): Json<serde_json::Value>) -> Json<serde_json::Value> {
    Json(crate::auth::keys::scope_plan_fixture(
        "owner",
        &body,
        &["backing-node"],
    ))
}

async fn scope_mint(
    State(state): State<Arc<ScopeIssuerState>>,
    Json(body): Json<serde_json::Value>,
) -> Json<serde_json::Value> {
    let n = state.mints.fetch_add(1, Ordering::SeqCst) + 1;
    Json(serde_json::json!({
        "id": format!("provider-key-{n}"),
        "full_key": format!("plaintext-key-{n}"),
        "scopes": "proxy read",
        "state_version": n,
        "allowed_service_ids": body["allowed_service_ids"],
        "allowed_node_ids": body["allowed_node_ids"],
        "allow_all_services": false,
        "allow_all_nodes": false,
    }))
}

async fn scope_revoke(
    State(state): State<Arc<ScopeIssuerState>>,
    Path(id): Path<String>,
) -> StatusCode {
    state.revoked.lock().unwrap().push(id);
    StatusCode::NO_CONTENT
}

pub(super) fn scope_issuer_router() -> Router {
    let state = Arc::new(ScopeIssuerState::default());
    Router::new()
        .route("/api/v1/user-services", get(scope_services))
        .route("/api/v1/api-keys/scope-plan", post(scope_plan))
        .route("/api/v1/api-keys", post(scope_mint))
        .route("/api/v1/api-keys/{id}", delete(scope_revoke))
        .with_state(state)
}

pub(super) struct MongoNativePool {
    store: Arc<MongoSandboxStore>,
    pub(super) scope: HomeVolumeScope,
    claim: Mutex<Option<NativePoolClaim>>,
    disk: Mutex<Option<HomeVolumeAttachment>>,
}

impl MongoNativePool {
    pub(super) fn new(store: Arc<MongoSandboxStore>) -> Arc<Self> {
        Arc::new(Self {
            store,
            scope: HomeVolumeScope::from_authority(
                "kubernetes-pvc-v1",
                &["remote", "runtime", "deployment"],
            )
            .unwrap(),
            claim: Mutex::new(None),
            disk: Mutex::new(None),
        })
    }
}

#[async_trait::async_trait]
impl HomeVolumeStore for MongoNativePool {
    fn allocation_scope(&self) -> Option<HomeVolumeScope> {
        Some(self.scope.clone())
    }

    async fn inventory(&self) -> layer3_adapter::Result<Vec<HomeVolumeAttachment>> {
        Ok(self.disk.lock().unwrap().iter().cloned().collect())
    }

    async fn prepare(&self, _: &HomeVolumeRequest) -> layer3_adapter::Result<HomeVolumeReceipt> {
        Err(layer3_adapter::AdapterError::Unsupported(
            "native pool home uses claim and adopt".into(),
        ))
    }

    async fn verify(&self, attachment: &HomeVolumeAttachment) -> layer3_adapter::Result<()> {
        assert_eq!(self.disk.lock().unwrap().as_ref(), Some(attachment));
        Ok(())
    }

    async fn remove(
        &self,
        _: &HomeVolumeRequest,
        _: Option<&HomeVolumeReceipt>,
    ) -> layer3_adapter::Result<()> {
        *self.disk.lock().unwrap() = None;
        Ok(())
    }
}

#[async_trait::async_trait]
impl NativePoolControl for MongoNativePool {
    async fn inventory_claims(&self) -> layer3_adapter::Result<Vec<NativePoolClaim>> {
        Ok(self.claim.lock().unwrap().iter().cloned().collect())
    }

    async fn reclaim_claim(&self, _: &NativePoolClaim) -> layer3_adapter::Result<()> {
        *self.claim.lock().unwrap() = None;
        Ok(())
    }

    async fn cleanup_retained_home(&self, _: &HomeVolumeAttachment) -> layer3_adapter::Result<()> {
        Ok(())
    }

    fn plan(&self, _: &NativePoolSpec) -> layer3_adapter::Result<NativePoolConfiguration> {
        Err(layer3_adapter::AdapterError::Unsupported(
            "fixture pool plan unavailable".into(),
        ))
    }

    async fn configure_planned(
        &self,
        _: &NativePoolConfiguration,
        _: u32,
    ) -> layer3_adapter::Result<NativePoolStatus> {
        Err(layer3_adapter::AdapterError::Unsupported(
            "fixture pool configure unavailable".into(),
        ))
    }

    async fn inventory(&self) -> layer3_adapter::Result<Vec<NativePoolStatus>> {
        Ok(vec![])
    }

    async fn resize(
        &self,
        _: &NativePoolBinding,
        _: u32,
    ) -> layer3_adapter::Result<NativePoolStatus> {
        Err(layer3_adapter::AdapterError::Unsupported(
            "fixture pool resize unavailable".into(),
        ))
    }

    async fn claim(
        &self,
        request: &NativePoolClaimRequest,
    ) -> layer3_adapter::Result<NativePoolClaim> {
        self.claim_named(request, "claim").await
    }

    async fn claim_named(
        &self,
        request: &NativePoolClaimRequest,
        allocation_key: &str,
    ) -> layer3_adapter::Result<NativePoolClaim> {
        let stored = self
            .store
            .get_sandbox(&SandboxId(request.home.sandbox_id.clone()))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            stored
                .lifecycle
                .home
                .as_ref()
                .unwrap()
                .native_pool
                .as_ref()
                .unwrap()
                .request,
            *request
        );
        let claim = self
            .claim
            .lock()
            .unwrap()
            .get_or_insert_with(|| NativePoolClaim {
                request: request.clone(),
                name: allocation_key.into(),
                uid: "claim-uid".into(),
                resource_version: "1".into(),
                sandbox_name: None,
            })
            .clone();
        Ok(claim)
    }

    async fn observe_claim(
        &self,
        original: &NativePoolClaim,
    ) -> layer3_adapter::Result<NativePoolClaim> {
        let mut claim = original.clone();
        claim.sandbox_name = Some("retained-crd".into());
        *self.claim.lock().unwrap() = Some(claim.clone());
        Ok(claim)
    }

    async fn adopt_home(
        &self,
        original: &NativePoolClaim,
    ) -> layer3_adapter::Result<HomeVolumeAttachment> {
        let disk = HomeVolumeAttachment {
            request: original.request.home.clone(),
            receipt: HomeVolumeReceipt {
                native_authority: Some(Box::new(NativePoolHomeOrigin {
                    claim: original.clone(),
                    sandbox_uid: "original-uid".into(),
                    pvc_uid: "pvc-uid".into(),
                })),
                volume_id: original.request.home.volume_id.clone(),
                request_sha256: original.request.home.computed_sha256(),
                storage_reference: "home-retained-crd".into(),
                storage_generation: "pvc-uid".into(),
            },
        };
        *self.disk.lock().unwrap() = Some(disk.clone());
        Ok(disk)
    }

    async fn plan_cleanup(
        &self,
        original: &NativePoolCleanup,
    ) -> layer3_adapter::Result<NativePoolCleanup> {
        let mut next = original.clone();
        if let Some(claim) = self.claim.lock().unwrap().clone() {
            next.claim = Some(claim);
        }
        if next
            .claim
            .as_ref()
            .is_some_and(|claim| claim.sandbox_name.is_some())
        {
            next.members = vec![NativePoolMember {
                pvc_uid: None,
                name: "retained-crd".into(),
                uid: "original-uid".into(),
            }];
        }
        Ok(next)
    }

    async fn cleanup(&self, _: &NativePoolCleanup) -> layer3_adapter::Result<()> {
        *self.claim.lock().unwrap() = None;
        Ok(())
    }
}
