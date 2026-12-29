use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};

use layer2_core::{
    ActivityQuery, ActivityRecord, ActivityService, ActivityStore, Page, PlatformSettings,
    PlatformSettingsService, PlatformSettingsStore, StoreError, StoredPlatformSettings,
};

use cma_trigger::{LaunchPolicy, LaunchPolicySource, LiveLaunchPolicy};
use layer2_core::{
    sandbox::task_experience::TaskExperiencePolicy, trigger_domain::LaunchServiceError, SubjectId,
};

struct CountedSettings {
    result: Mutex<Result<StoredPlatformSettings, StoreError>>,
    reads: AtomicUsize,
}

impl CountedSettings {
    fn available(enabled: bool, orchestration_paused: bool) -> Arc<Self> {
        let mut settings = PlatformSettings::default();
        settings.triggers.enabled = enabled;
        settings.triggers.orchestration_paused = orchestration_paused;
        Arc::new(Self {
            result: Mutex::new(Ok(StoredPlatformSettings {
                changes: Default::default(),
                revision: 1,
                settings,
            })),
            reads: AtomicUsize::new(0),
        })
    }

    fn set_triggers(&self, enabled: bool, orchestration_paused: bool) {
        let mut result = self.result.lock().unwrap();
        let stored = result.as_mut().expect("settings remain available");
        stored.revision += 1;
        stored.settings.triggers.enabled = enabled;
        stored.settings.triggers.orchestration_paused = orchestration_paused;
    }

    fn fail_with(&self, error: StoreError) {
        *self.result.lock().unwrap() = Err(error);
    }

    fn read_count(&self) -> usize {
        self.reads.load(Ordering::SeqCst)
    }
}

#[async_trait::async_trait]
impl PlatformSettingsStore for CountedSettings {
    async fn read(&self) -> Result<StoredPlatformSettings, StoreError> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        self.result.lock().unwrap().clone()
    }

    async fn replace_audited(
        &self,
        _expected_revision: u64,
        _settings: &PlatformSettings,
        _: &layer2_core::PlatformSettingChanges,
        _: &layer2_core::ActivityRecord,
    ) -> Result<StoredPlatformSettings, StoreError> {
        unreachable!("launch policy reads never replace platform settings")
    }
}

struct NoopActivity;

#[async_trait::async_trait]
impl ActivityStore for NoopActivity {
    async fn append(&self, _record: &ActivityRecord) -> Result<(), StoreError> {
        Ok(())
    }

    async fn list(&self, _query: &ActivityQuery) -> Result<Page<ActivityRecord>, StoreError> {
        Ok(Page::new(Vec::new(), None))
    }
}

fn live_policy(store: Arc<CountedSettings>) -> LiveLaunchPolicy {
    let settings = Arc::new(PlatformSettingsService::new(
        store,
        ActivityService::new(Arc::new(NoopActivity)),
    ));
    LiveLaunchPolicy::new(settings, Default::default())
}

#[tokio::test]
async fn policy_projects_both_trigger_controls_exactly() {
    let store = CountedSettings::available(true, false);
    let policy = live_policy(store);

    assert_eq!(
        policy.current_launch_policy().await,
        Ok(LaunchPolicy {
            enabled: true,
            orchestration_paused: false,
            visitor_launches_per_day: 5,
        })
    );
}

#[tokio::test]
async fn policy_reads_settings_again_and_observes_later_changes() {
    let store = CountedSettings::available(true, false);
    let policy = live_policy(Arc::clone(&store));
    assert_eq!(
        policy.current_launch_policy().await.unwrap(),
        LaunchPolicy {
            enabled: true,
            orchestration_paused: false,
            visitor_launches_per_day: 5,
        }
    );

    store.set_triggers(false, true);

    assert_eq!(
        policy.current_launch_policy().await.unwrap(),
        LaunchPolicy {
            enabled: false,
            orchestration_paused: true,
            visitor_launches_per_day: 5,
        }
    );
    assert_eq!(store.read_count(), 2);
}

#[tokio::test]
async fn settings_failures_return_one_sanitized_unavailable_error() {
    const BACKEND_DETAIL: &str = "settings database node rejected the read";

    let store = CountedSettings::available(true, false);
    store.fail_with(StoreError::Unavailable(BACKEND_DETAIL.into()));
    let policy = live_policy(Arc::clone(&store));

    let error = policy.current_launch_policy().await.unwrap_err();
    assert_eq!(
        error,
        LaunchServiceError::Unavailable("platform settings are unavailable".into())
    );
    assert!(!error.to_string().contains(BACKEND_DETAIL));
    assert_eq!(store.read_count(), 1);
}

#[tokio::test]
async fn visitor_allowance_changes_share_the_trigger_settings_read() {
    let store = CountedSettings::available(true, false);
    let policy = live_policy(store.clone());
    for limit in [7, 2] {
        store
            .result
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .settings
            .limits
            .visitor_max_launches_per_day = limit;
        assert_eq!(
            policy
                .current_launch_policy()
                .await
                .unwrap()
                .visitor_launches_per_day,
            limit
        );
    }
    assert_eq!(store.read_count(), 2);
}

#[test]
fn machine_launch_admission_uses_desktop_capability_for_the_exact_owner() {
    let settings = Arc::new(PlatformSettingsService::new(
        CountedSettings::available(true, false),
        ActivityService::new(Arc::new(NoopActivity)),
    ));
    let task_policy: TaskExperiencePolicy = serde_json::from_value(serde_json::json!({
        "mode": "accounts",
        "accounts": ["allowed-owner"],
        "capabilities": ["desktop_enable"]
    }))
    .unwrap();
    let policy = LiveLaunchPolicy::new(settings.clone(), Arc::new(task_policy));
    assert!(policy.allows_machine(&SubjectId::new("allowed-owner")));
    assert!(!policy.allows_machine(&SubjectId::new("other-owner")));
    let task_policy: TaskExperiencePolicy = serde_json::from_value(serde_json::json!({
        "mode": "all",
        "accounts": [],
        "capabilities": ["browser_takeover"]
    }))
    .unwrap();
    let policy = LiveLaunchPolicy::new(settings, Arc::new(task_policy));
    assert!(!policy.allows_machine(&SubjectId::new("allowed-owner")));
}
