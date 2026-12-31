use std::sync::{Arc, Mutex};

use axum::{
    body::{to_bytes, Body},
    http::{header, Method, Request},
    Router,
};
use cma_api_rest::{
    rest::admin::{router, AdminState},
    AuthenticatedSubject,
};
use layer2_core::{
    budget::{
        BudgetError, CloudObservationInput, ObservationError, PlatformAdmissionState,
        PlatformSpendLedger, PlatformSpendService, PlatformSpendState,
    },
    profiles::store::InMemoryProfileStore,
    sandbox::{store::InMemorySandboxStore, SandboxOperatorService, StoredSandboxRetirement},
    ActivityQuery, ActivityRecord, ActivityService, ActivityStore, Authorization, Capability, Page,
    PlatformSettingChanges, PlatformSettings, PlatformSettingsService, PlatformSettingsStore,
    StoreError, StoredPlatformSettings, SubjectId,
};
use serde_json::Value;
use tower::ServiceExt;

#[derive(Default)]
struct Activity(Mutex<Vec<ActivityRecord>>);

#[async_trait::async_trait]
impl ActivityStore for Activity {
    async fn append(&self, record: &ActivityRecord) -> Result<(), StoreError> {
        self.0.lock().unwrap().push(record.clone());
        Ok(())
    }

    async fn list(&self, _: &ActivityQuery) -> Result<Page<ActivityRecord>, StoreError> {
        Ok(Page::new(self.0.lock().unwrap().clone(), None))
    }
}

struct Settings(Mutex<StoredPlatformSettings>);

#[async_trait::async_trait]
impl PlatformSettingsStore for Settings {
    async fn read(&self) -> Result<StoredPlatformSettings, StoreError> {
        Ok(self.0.lock().unwrap().clone())
    }

    async fn replace_audited(
        &self,
        expected_revision: u64,
        settings: &PlatformSettings,
        changes: &PlatformSettingChanges,
        _: &ActivityRecord,
    ) -> Result<StoredPlatformSettings, StoreError> {
        let mut stored = self.0.lock().unwrap();
        if stored.revision != expected_revision {
            return Err(StoreError::RevisionConflict {
                expected: expected_revision,
                actual: stored.revision,
            });
        }
        *stored = StoredPlatformSettings {
            revision: expected_revision + 1,
            settings: settings.clone(),
            changes: changes.clone(),
        };
        Ok(stored.clone())
    }
}

#[derive(Default)]
pub(super) struct Ledger(Mutex<Vec<CloudObservationInput>>);

impl Ledger {
    pub(super) fn observed(&self) -> Vec<(u64, u64)> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .map(|input| (input.observed_through, input.units))
            .collect()
    }
}

#[async_trait::async_trait]
impl PlatformSpendLedger for Ledger {
    async fn admission_state(&self, _: u64) -> Result<PlatformAdmissionState, BudgetError> {
        Ok(PlatformAdmissionState::default())
    }

    async fn spend_state(&self, _: u64) -> Result<PlatformSpendState, BudgetError> {
        Ok(PlatformSpendState {
            metering_enabled: true,
            settings_revision: 7,
            levels: None,
            committed: None,
            ledger: None,
        })
    }

    async fn record_cloud_observation(
        &self,
        input: CloudObservationInput,
        _: u64,
    ) -> Result<PlatformSpendState, ObservationError> {
        self.0.lock().unwrap().push(input);
        self.spend_state(0)
            .await
            .map_err(|_| ObservationError::Unavailable)
    }
}

pub(super) fn fixture(enable_spend: bool) -> (Router, Arc<Ledger>) {
    let activity = ActivityService::new(Arc::new(Activity::default()));
    let settings = Arc::new(
        PlatformSettingsService::new(
            Arc::new(Settings(Mutex::new(StoredPlatformSettings {
                revision: 0,
                settings: PlatformSettings::default(),
                changes: Default::default(),
            }))),
            activity.clone(),
        )
        .with_model_budget_writes_enabled(true)
        .with_platform_spend_writes_enabled(true),
    );
    let sandboxes = Arc::new(InMemorySandboxStore::default());
    let retirement = Arc::new(StoredSandboxRetirement::new(sandboxes.clone()));
    let operators = Arc::new(SandboxOperatorService::new(
        sandboxes,
        Arc::new(InMemoryProfileStore::default()),
        retirement,
        activity.clone(),
    ));
    let ledger = Arc::new(Ledger::default());
    let mut state = AdminState::new(settings, operators, activity.clone());
    if enable_spend {
        state = state.with_platform_spend(Arc::new(
            PlatformSpendService::new(ledger.clone(), activity).with_writes_enabled(true),
        ));
    }
    (router(state), ledger)
}

pub(super) async fn request(
    router: &Router,
    method: Method,
    path: &str,
    authorized: bool,
    body: Option<Value>,
) -> (u16, Value) {
    let capabilities = if authorized {
        vec![Capability::ConfigurePlatform]
    } else {
        vec![]
    };
    request_with_capabilities(router, method, path, capabilities, body).await
}

pub(super) async fn request_with_capabilities(
    router: &Router,
    method: Method,
    path: &str,
    capabilities: impl IntoIterator<Item = Capability>,
    body: Option<Value>,
) -> (u16, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .extension(AuthenticatedSubject(SubjectId::new("money-fixture")))
        .extension(Authorization::new(capabilities));
    let body = match body {
        Some(value) => {
            request = request.header(header::CONTENT_TYPE, "application/json");
            Body::from(value.to_string())
        }
        None => Body::empty(),
    };
    let response = router
        .clone()
        .oneshot(request.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status().as_u16();
    let body = to_bytes(response.into_body(), 256 * 1024).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap())
}
