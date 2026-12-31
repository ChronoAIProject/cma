use std::sync::{Arc, Mutex};

use cma_platform::activity::{ActivityQuery, ActivityRecord};
use cma_platform::activity_service::{ActivityService, ActivityStore};
use cma_platform::platform::PlatformSettings;
use cma_platform::platform_service::{
    PlatformSettingChanges, PlatformSettingsService, PlatformSettingsStore, StoredPlatformSettings,
};
use cma_platform::profile_authoring::repositories::RepositoryResolver;
use cma_platform::profiles::authoring::{AuthoringSourceError, RepositoryRequest};
use cma_platform::runtime_switches::{
    BooleanDiff, ChangeCommand, ChangeId, ChangeReceipt, ReasonCode, SwitchFailure,
};
use cma_platform::switch_storage::rows::{receipt, receipt_document};
use cma_runtime_policy::{Revision, RuntimeSwitchKey, SnapshotVersion, SwitchValues};
use cma_types::{Authorization, Caller, Capability, Page, StoreError, SubjectId};
use mongodb::bson::DateTime;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use uuid::Uuid;

#[test]
fn activity_batch_retry_requires_confirmed_duplicate_only_reply() {
    use cma_platform::rules::confirmed_activity_duplicate_batch;

    assert!(confirmed_activity_duplicate_batch(false, &[11000, 11000]));
    assert!(!confirmed_activity_duplicate_batch(false, &[]));
    assert!(!confirmed_activity_duplicate_batch(false, &[11000, 121]));
    assert!(!confirmed_activity_duplicate_batch(true, &[11000]));
}

#[test]
fn activity_index_selection_keeps_fallback_and_scoped_queries() {
    use cma_platform::rules::{activity_query_index, ActivityQueryIndex};

    assert!(matches!(
        activity_query_index(true, false, false, true, true),
        ActivityQueryIndex::Audit
    ));
    assert!(matches!(
        activity_query_index(true, false, false, false, true),
        ActivityQueryIndex::Global
    ));
    for (exclude, actor, action, audit, global) in [
        (false, false, false, true, true),
        (true, true, false, true, true),
        (true, false, true, true, true),
        (true, false, false, false, false),
    ] {
        assert!(matches!(
            activity_query_index(exclude, actor, action, audit, global),
            ActivityQueryIndex::Unhinted
        ));
    }
}

struct FixtureStore(Mutex<StoredPlatformSettings>);

#[async_trait::async_trait]
impl PlatformSettingsStore for FixtureStore {
    async fn read(&self) -> Result<StoredPlatformSettings, StoreError> {
        Ok(self.0.lock().unwrap().clone())
    }

    async fn replace_audited(
        &self,
        expected_revision: u64,
        settings: &PlatformSettings,
        changes: &PlatformSettingChanges,
        _audit: &ActivityRecord,
    ) -> Result<StoredPlatformSettings, StoreError> {
        let mut current = self.0.lock().unwrap();
        assert_eq!(expected_revision, current.revision);
        *current = StoredPlatformSettings {
            revision: expected_revision + 1,
            settings: settings.clone(),
            changes: changes.clone(),
        };
        Ok(current.clone())
    }
}

#[async_trait::async_trait]
impl ActivityStore for FixtureStore {
    async fn append(&self, _: &ActivityRecord) -> Result<(), StoreError> {
        Ok(())
    }

    async fn list(&self, _: &ActivityQuery) -> Result<Page<ActivityRecord>, StoreError> {
        Ok(Page::new(Vec::new(), None))
    }
}

#[tokio::test]
async fn owner_quota_preflight_orders_refusals_before_store_and_audit() {
    use cma_platform::platform_service::{SandboxQuotaOverride, SandboxQuotaStore};
    use cma_types::{ActivityAction, CoreError};

    #[derive(Debug, PartialEq, Eq)]
    enum Call {
        Settings,
        Quota(SubjectId),
        Change(SubjectId, u64, Option<u16>),
        Audit(ActivityAction),
    }

    #[derive(Default)]
    struct Ports {
        raw_default: Mutex<u32>,
        calls: Mutex<Vec<Call>>,
    }

    #[async_trait::async_trait]
    impl PlatformSettingsStore for Ports {
        async fn read(&self) -> Result<StoredPlatformSettings, StoreError> {
            self.calls.lock().unwrap().push(Call::Settings);
            let mut settings = PlatformSettings::default();
            settings.limits.max_sandboxes_per_user = *self.raw_default.lock().unwrap();
            Ok(StoredPlatformSettings {
                revision: 4,
                settings,
                changes: PlatformSettingChanges::new(),
            })
        }

        async fn replace_audited(
            &self,
            _: u64,
            _: &PlatformSettings,
            _: &PlatformSettingChanges,
            _: &ActivityRecord,
        ) -> Result<StoredPlatformSettings, StoreError> {
            unreachable!("owner quotas have a separate revision fence")
        }
    }

    #[async_trait::async_trait]
    impl SandboxQuotaStore for Ports {
        async fn read_quota(
            &self,
            owner: &SubjectId,
        ) -> Result<(SandboxQuotaOverride, Option<u16>), StoreError> {
            self.calls.lock().unwrap().push(Call::Quota(owner.clone()));
            Ok((
                SandboxQuotaOverride {
                    revision: 12,
                    limit: None,
                },
                None,
            ))
        }

        async fn change_quota(
            &self,
            owner: &SubjectId,
            revision: u64,
            limit: Option<u16>,
        ) -> Result<(SandboxQuotaOverride, Option<u16>), StoreError> {
            self.calls
                .lock()
                .unwrap()
                .push(Call::Change(owner.clone(), revision, limit));
            Ok((
                SandboxQuotaOverride {
                    revision: revision + 1,
                    limit,
                },
                Some(30),
            ))
        }
    }

    #[async_trait::async_trait]
    impl ActivityStore for Ports {
        async fn append(&self, record: &ActivityRecord) -> Result<(), StoreError> {
            self.calls.lock().unwrap().push(Call::Audit(record.action));
            Ok(())
        }

        async fn list(&self, _: &ActivityQuery) -> Result<Page<ActivityRecord>, StoreError> {
            unreachable!("quota auditing only appends")
        }
    }

    let ports = Arc::new(Ports::default());
    let service = PlatformSettingsService::new(ports.clone(), ActivityService::new(ports.clone()));
    let operator = Caller::new(
        SubjectId::new("operator"),
        Authorization::new([Capability::ConfigurePlatform]),
    );
    let guest = Caller::new(SubjectId::new("guest"), Authorization::new([]));
    let max_revision = 9_007_199_254_740_991;
    let owner = SubjectId::new("é".repeat(128));
    assert_eq!(
        service
            .change_sandbox_quota(&guest, SubjectId::new(""), max_revision, None)
            .await,
        Err(CoreError::Forbidden)
    );
    for invalid in [
        "",
        " owner",
        "owner\u{2003}",
        "owner\u{0080}",
        &"é".repeat(129),
    ] {
        assert_eq!(
            service
                .change_sandbox_quota(&operator, SubjectId::new(invalid), max_revision, None)
                .await,
            Err(CoreError::InvalidRequest("Invalid owner ID.".into()))
        );
    }
    assert_eq!(
        service
            .change_sandbox_quota(&operator, owner.clone(), max_revision, None)
            .await,
        Err(CoreError::InvalidRequest("Invalid quota revision.".into()))
    );
    assert_eq!(
        service.sandbox_quota(&operator, owner.clone()).await,
        Err(CoreError::RuntimeUnavailable(
            "Sandbox quotas unavailable".into()
        ))
    );
    assert!(ports.calls.lock().unwrap().is_empty());

    let service = service.with_sandbox_quotas(ports.clone());
    *ports.raw_default.lock().unwrap() = 65_536;
    assert_eq!(
        service.sandbox_quota(&operator, owner.clone()).await,
        Err(CoreError::RuntimeUnavailable(
            "Invalid Sandbox limit".into()
        ))
    );
    assert_eq!(
        std::mem::take(&mut *ports.calls.lock().unwrap()),
        [Call::Settings]
    );

    *ports.raw_default.lock().unwrap() = 65_535;
    let read = service
        .sandbox_quota(&operator, owner.clone())
        .await
        .unwrap();
    assert_eq!(
        (read.revision, read.default_limit, read.effective_limit),
        (12, 65_535, 65_535)
    );
    assert_eq!(read.owner, owner);
    assert_eq!(read.override_limit, None);
    let changed = service
        .change_sandbox_quota(&operator, owner.clone(), max_revision - 1, Some(50))
        .await
        .unwrap();
    assert_eq!(
        (
            changed.revision,
            changed.override_limit,
            changed.effective_limit
        ),
        (max_revision, Some(50), 30)
    );
    assert_eq!(
        *ports.calls.lock().unwrap(),
        [
            Call::Settings,
            Call::Quota(owner.clone()),
            Call::Audit(ActivityAction::Read),
            Call::Settings,
            Call::Change(owner, max_revision - 1, Some(50)),
            Call::Audit(ActivityAction::Configure),
        ]
    );
}

#[tokio::test]
async fn stale_settings_edit_refuses_before_calling_merge() {
    use cma_types::CoreError;
    let store = Arc::new(FixtureStore(Mutex::new(StoredPlatformSettings {
        revision: 4,
        settings: PlatformSettings::default(),
        changes: PlatformSettingChanges::new(),
    })));
    let service = PlatformSettingsService::new(store.clone(), ActivityService::new(store.clone()));
    let operator = Caller::new(
        SubjectId::new("operator"),
        Authorization::new([Capability::ConfigurePlatform]),
    );
    let stale = service
        .edit_platform::<CoreError>(&operator, 3, |_| panic!("stale edits do not merge"))
        .await;
    assert_eq!(
        stale,
        Err(CoreError::InvalidState(
            "platform settings changed: expected revision 3, found 4".into()
        ))
    );
    let refusal = CoreError::InvalidRequest("fixture merge refusal".into());
    let current = service
        .edit_platform(&operator, 4, |_| Err(refusal.clone()))
        .await;
    assert_eq!(current, Err(refusal));
    assert_eq!(store.read().await.unwrap().revision, 4);
}

#[tokio::test]
async fn platform_edit_preserves_or_restarts_the_stored_grace() {
    let mut initial = PlatformSettings::default();
    initial.inactivity.auto_pause_enabled = true;
    initial.inactivity.grace_started_at = Some("2026-01-02T03:04:05Z".into());
    let store = Arc::new(FixtureStore(Mutex::new(StoredPlatformSettings {
        revision: 4,
        settings: initial.clone(),
        changes: PlatformSettingChanges::new(),
    })));
    let service = PlatformSettingsService::new(store.clone(), ActivityService::new(store.clone()));
    let caller = Caller::new(
        SubjectId::new("operator-a"),
        Authorization::new([Capability::ConfigurePlatform]),
    );
    let mut edit = initial;
    edit.inactivity.grace_started_at = Some("2026-10-02T03:04:05Z".into());
    let preserved = service.configure_platform(&caller, 4, &edit).await.unwrap();
    assert_eq!(
        preserved.settings.inactivity.grace_started_at.as_deref(),
        Some("2026-01-02T03:04:05Z")
    );
    edit.inactivity.pause_after_seconds = 1200;
    let restarted = service.configure_platform(&caller, 5, &edit).await.unwrap();
    assert!(restarted
        .settings
        .inactivity
        .grace_started_at
        .as_deref()
        .is_some_and(|stamp| stamp != "2026-01-02T03:04:05Z" && stamp != "2026-10-02T03:04:05Z"));
    edit.inactivity.auto_pause_enabled = false;
    let disabled = service.configure_platform(&caller, 6, &edit).await.unwrap();
    assert_eq!(disabled.settings.inactivity.grace_started_at, None);
    assert_eq!(disabled.revision, 7);
    assert_eq!(disabled.changes["auto_pause"].revision, 7);
    assert_eq!(disabled.changes["idle_threshold"].revision, 6);
}

#[tokio::test]
async fn trigger_pause_does_audited_cas_or_records_an_unchanged_revision() {
    use cma_types::{CoreError, DetailKey};

    #[derive(Debug, PartialEq, Eq)]
    enum Call {
        Read(u64),
        Replace(u64, bool, String, String),
        Audit(String, String),
    }

    struct State {
        stored: StoredPlatformSettings,
        conflicts: usize,
        calls: Vec<Call>,
    }

    struct RecordingStore(Mutex<State>);

    fn audit_values(record: &ActivityRecord) -> (String, String) {
        assert_eq!(record.actor, Some(SubjectId::new("operator-a")));
        (
            record.detail.get(DetailKey::Revision).unwrap().into(),
            record.detail.get(DetailKey::Status).unwrap().into(),
        )
    }

    #[async_trait::async_trait]
    impl PlatformSettingsStore for RecordingStore {
        async fn read(&self) -> Result<StoredPlatformSettings, StoreError> {
            let mut state = self.0.lock().unwrap();
            let revision = state.stored.revision;
            state.calls.push(Call::Read(revision));
            Ok(state.stored.clone())
        }

        async fn replace_audited(
            &self,
            expected: u64,
            settings: &PlatformSettings,
            changes: &PlatformSettingChanges,
            audit: &ActivityRecord,
        ) -> Result<StoredPlatformSettings, StoreError> {
            let mut state = self.0.lock().unwrap();
            assert_eq!(expected, state.stored.revision);
            let (revision, status) = audit_values(audit);
            state.calls.push(Call::Replace(
                expected,
                settings.triggers.orchestration_paused,
                revision,
                status,
            ));
            state.stored.revision += 1;
            if state.conflicts > 0 {
                state.conflicts -= 1;
                return Err(StoreError::RevisionConflict {
                    expected,
                    actual: state.stored.revision,
                });
            }
            state.stored.settings = settings.clone();
            state.stored.changes = changes.clone();
            Ok(state.stored.clone())
        }
    }

    #[async_trait::async_trait]
    impl ActivityStore for RecordingStore {
        async fn append(&self, record: &ActivityRecord) -> Result<(), StoreError> {
            let (revision, status) = audit_values(record);
            self.0
                .lock()
                .unwrap()
                .calls
                .push(Call::Audit(revision, status));
            Ok(())
        }

        async fn list(&self, _: &ActivityQuery) -> Result<Page<ActivityRecord>, StoreError> {
            panic!("trigger pause listed activity")
        }
    }

    let store = Arc::new(RecordingStore(Mutex::new(State {
        stored: StoredPlatformSettings {
            revision: 10,
            settings: PlatformSettings::default(),
            changes: PlatformSettingChanges::new(),
        },
        conflicts: 1,
        calls: Vec::new(),
    })));
    let service = PlatformSettingsService::new(store.clone(), ActivityService::new(store.clone()));
    let caller = |authorization| Caller::new(SubjectId::new("operator-a"), authorization);
    assert_eq!(
        service.pause_triggers(&caller(Authorization::none())).await,
        Err(CoreError::Forbidden)
    );
    assert!(store.0.lock().unwrap().calls.is_empty());

    let operator = caller(Authorization::new([Capability::ConfigurePlatform]));
    let paused = service.pause_triggers(&operator).await.unwrap();
    assert_eq!(paused.revision, 12);
    assert!(paused.settings.triggers.orchestration_paused);
    assert_eq!(service.pause_triggers(&operator).await.unwrap(), paused);
    let running = service.resume_triggers(&operator).await.unwrap();
    assert_eq!(running.revision, 13);
    assert!(!running.settings.triggers.orchestration_paused);
    assert_eq!(
        store.0.lock().unwrap().calls,
        [
            Call::Read(10),
            Call::Replace(10, true, "11".into(), "paused".into()),
            Call::Read(11),
            Call::Replace(11, true, "12".into(), "paused".into()),
            Call::Read(12),
            Call::Audit("12".into(), "paused".into()),
            Call::Read(12),
            Call::Replace(12, false, "13".into(), "running".into()),
        ]
    );

    {
        let mut state = store.0.lock().unwrap();
        state.conflicts = 4;
        state.calls.clear();
    }
    assert_eq!(
        service.pause_triggers(&operator).await,
        Err(CoreError::InvalidState(
            "platform settings kept changing while trigger orchestration was updated".into()
        ))
    );
    let state = store.0.lock().unwrap();
    assert!(!state.stored.settings.triggers.orchestration_paused);
    assert_eq!(
        state.calls,
        [
            Call::Read(13),
            Call::Replace(13, true, "14".into(), "paused".into()),
            Call::Read(14),
            Call::Replace(14, true, "15".into(), "paused".into()),
            Call::Read(15),
            Call::Replace(15, true, "16".into(), "paused".into()),
            Call::Read(16),
            Call::Replace(16, true, "17".into(), "paused".into()),
        ]
    );
}

#[tokio::test]
async fn repository_visibility_refuses_before_requesting_a_reference() {
    for body in [
        r#"{"full_name":"owner/repo","html_url":"https://github.com/owner/repo","default_branch":"main","private":true,"disabled":false}"#,
        r#"{"full_name":"owner/repo","html_url":"https://github.com/owner/repo","default_branch":"main","private":false,"disabled":true}"#,
    ] {
        let listen = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let origin = format!("http://{}", listen.local_addr().unwrap())
            .parse()
            .unwrap();
        let served = tokio::spawn(async move {
            let (mut stream, _) = listen.accept().await.unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                request.push(stream.read_u8().await.unwrap());
            }
            assert!(request.starts_with(b"GET /repos/owner/repo HTTP/1.1\r\n"));
            stream
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
        });
        let resolver = RepositoryResolver {
            http: reqwest::Client::builder()
                .no_proxy()
                .timeout(std::time::Duration::from_secs(2))
                .build()
                .unwrap(),
            origin,
        };
        let error = resolver
            .resolve(&RepositoryRequest {
                url: "https://github.com/owner/repo".into(),
                reference: None,
            })
            .await
            .unwrap_err();
        served.await.unwrap();
        assert_eq!(error, AuthoringSourceError::RepositoryNotFound);
    }
}

#[test]
fn runtime_switch_command_validates_changes_and_orders_resets() {
    use RuntimeSwitchKey::{
        ActivityReadSampling, ReadFrameBudget, RetiredContextRetry, SilentSignIn,
    };

    let mut set = SwitchValues::default();
    set.insert(ReadFrameBudget, false);
    let command = ChangeCommand {
        expected_epoch: Uuid::from_u128(1),
        expected_revision: Revision::new(17).unwrap(),
        operation_id: Uuid::from_u128(2),
        set,
        reset_keys: vec![SilentSignIn, ActivityReadSampling],
        reason_code: ReasonCode::Configure,
        issue_number: Some(1),
    };
    let mut ordered = command.clone();
    ordered.reset_keys = vec![ActivityReadSampling, SilentSignIn];
    assert_eq!(command.clone().validate(), Ok(ordered));

    let mut nil_epoch = command.clone();
    nil_epoch.expected_epoch = Uuid::nil();
    let mut nil_operation = command.clone();
    nil_operation.operation_id = Uuid::nil();
    let mut duplicate = command.clone();
    duplicate.reset_keys.push(SilentSignIn);
    let mut overlap = command.clone();
    overlap.reset_keys.push(ReadFrameBudget);
    let mut inactive_set = command.clone();
    inactive_set.set.insert(RetiredContextRetry, true);
    let mut inactive_reset = command.clone();
    inactive_reset.reset_keys.push(RetiredContextRetry);
    let mut empty = command.clone();
    empty.set = SwitchValues::default();
    empty.reset_keys.clear();
    let mut initializing = command.clone();
    initializing.reason_code = ReasonCode::Initialize;
    let mut zero_issue = command;
    zero_issue.issue_number = Some(0);

    for (case, invalid) in [
        ("nil epoch", nil_epoch),
        ("nil operation", nil_operation),
        ("duplicate reset", duplicate),
        ("key set and reset", overlap),
        ("inactive set key", inactive_set),
        ("inactive reset key", inactive_reset),
        ("empty edit", empty),
        ("reserved reason", initializing),
        ("zero issue number", zero_issue),
    ] {
        assert_eq!(
            invalid.validate(),
            Err(SwitchFailure::InvalidChange),
            "{case}"
        );
    }
}

#[test]
fn runtime_switch_change_ids_reject_only_nil_values() {
    let id = ChangeId {
        epoch: Uuid::from_u128(1 << 127),
        operation_id: Uuid::from_u128(u128::MAX),
    };
    assert_eq!(id.validate(), Ok(id));
    for invalid in [
        ChangeId {
            epoch: Uuid::nil(),
            ..id
        },
        ChangeId {
            operation_id: Uuid::nil(),
            ..id
        },
    ] {
        assert_eq!(invalid.validate(), Err(SwitchFailure::InvalidChange));
    }
}

#[tokio::test]
async fn runtime_switch_history_requires_both_capabilities_and_bounds() {
    use cma_platform::runtime_switches::{
        memory::MemorySwitchStore, RuntimeSwitchService, StoredSwitches,
    };
    use cma_runtime_policy::{Scope, SnapshotCell};

    let epoch = Uuid::from_u128(1);
    let store = Arc::new(MemorySwitchStore::seeded(StoredSwitches {
        version: SnapshotVersion::v1(epoch, Revision::ZERO),
        overrides: SwitchValues::default(),
    }));
    let service =
        RuntimeSwitchService::new(store, Arc::new(SnapshotCell::platform(Scope::AgentManager)))
            .with_writes_enabled(true);
    let caller =
        |capabilities| Caller::new(SubjectId::new("operator"), Authorization::new(capabilities));
    for capability in [Capability::ConfigurePlatform, Capability::ReadActivityLog] {
        assert_eq!(
            service
                .history(&caller(vec![capability]), Uuid::nil(), Revision::ZERO, 0)
                .await,
            Err(SwitchFailure::Forbidden)
        );
    }

    let operator = caller(vec![
        Capability::ConfigurePlatform,
        Capability::ReadActivityLog,
    ]);
    for (requested_epoch, limit) in [(Uuid::nil(), 1), (epoch, 0), (epoch, 101)] {
        assert_eq!(
            service
                .history(&operator, requested_epoch, Revision::ZERO, limit)
                .await,
            Err(SwitchFailure::InvalidChange)
        );
    }

    let change = ChangeCommand {
        expected_epoch: epoch,
        expected_revision: Revision::ZERO,
        operation_id: Uuid::from_u128(2),
        set: [(RuntimeSwitchKey::SilentSignIn, true)]
            .into_iter()
            .collect(),
        reset_keys: Vec::new(),
        reason_code: ReasonCode::Configure,
        issue_number: None,
    };
    let committed = service.change(&operator, change).await.unwrap();
    assert_eq!(committed.version.revision, Revision::new(1).unwrap());
    for limit in [1, 100] {
        assert_eq!(
            service
                .history(&operator, epoch, Revision::ZERO, limit)
                .await
                .unwrap()
                .as_slice(),
            std::slice::from_ref(&committed)
        );
    }
    assert!(service
        .history(&operator, epoch, committed.version.revision, 100)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn runtime_switch_change_fences_version_and_preserves_exact_diff() {
    use cma_platform::runtime_switches::{
        memory::MemorySwitchStore, RuntimeSwitchService, RuntimeSwitchStore, StoredSwitches,
    };
    use cma_runtime_policy::{Scope, SnapshotCell};

    let epoch = Uuid::from_u128(1);
    let initial_revision = Revision::new(i64::MAX - 1).unwrap();
    let next_revision = Revision::new(i64::MAX).unwrap();
    let silent = RuntimeSwitchKey::SilentSignIn;
    let timings = RuntimeSwitchKey::SandboxDetailTimings;
    let initial = StoredSwitches {
        version: SnapshotVersion::v1(epoch, initial_revision),
        overrides: [(timings, false)].into_iter().collect(),
    };
    let store = Arc::new(MemorySwitchStore::seeded(initial.clone()));
    let service = RuntimeSwitchService::new(
        store.clone(),
        Arc::new(SnapshotCell::platform(Scope::AgentManager)),
    )
    .with_writes_enabled(true);
    let operator = Caller::new(
        SubjectId::new("switch-operator"),
        Authorization::new([Capability::ConfigurePlatform]),
    );
    let command = ChangeCommand {
        expected_epoch: epoch,
        expected_revision: initial_revision,
        operation_id: Uuid::from_u128(2),
        set: [(silent, true)].into_iter().collect(),
        reset_keys: vec![timings],
        reason_code: ReasonCode::Configure,
        issue_number: Some(42),
    };

    for refused in [
        ChangeCommand {
            expected_epoch: Uuid::from_u128(7),
            ..command.clone()
        },
        ChangeCommand {
            expected_revision: next_revision,
            ..command.clone()
        },
    ] {
        let id = refused.id();
        assert_eq!(
            service.change(&operator, refused).await,
            Err(SwitchFailure::VersionConflict)
        );
        assert_eq!(store.read().await.unwrap(), initial);
        assert_eq!(store.receipt(id).await.unwrap(), None);
    }

    let receipt = service.change(&operator, command.clone()).await.unwrap();
    assert_eq!(receipt.id, command.id());
    assert_eq!(receipt.version, SnapshotVersion::v1(epoch, next_revision));
    assert_eq!(receipt.actor, SubjectId::new("switch-operator"));
    assert_eq!(receipt.reason_code, ReasonCode::Configure);
    assert_eq!(receipt.issue_number, Some(42));
    assert_eq!(
        receipt.diff,
        [
            BooleanDiff {
                key: timings,
                before_override: Some(false),
                after_override: None,
                before_effective: false,
                after_effective: true,
            },
            BooleanDiff {
                key: silent,
                before_override: None,
                after_override: Some(true),
                before_effective: false,
                after_effective: true,
            },
        ]
    );
    let stored = store.read().await.unwrap();
    assert_eq!(stored.version, receipt.version);
    assert_eq!(stored.overrides, [(silent, true)].into_iter().collect());
    let exhausted = ChangeCommand {
        expected_revision: next_revision,
        operation_id: Uuid::from_u128(3),
        ..command
    };
    let id = exhausted.id();
    assert_eq!(
        service.change(&operator, exhausted).await,
        Err(SwitchFailure::VersionConflict)
    );
    assert_eq!(store.read().await.unwrap(), stored);
    assert_eq!(store.receipt(id).await.unwrap(), None);
}

struct SwitchPortProbe {
    authority: cma_platform::runtime_switches::StoredSwitches,
    calls: Mutex<Vec<SwitchPortCall>>,
}

#[derive(Debug, PartialEq, Eq)]
enum SwitchPortCall {
    Read,
    Change(cma_platform::runtime_switches::AuthorizedChange),
    Receipt(ChangeId),
}

#[async_trait::async_trait]
impl cma_platform::runtime_switches::RuntimeSwitchStore for SwitchPortProbe {
    async fn read(&self) -> Result<cma_platform::runtime_switches::StoredSwitches, SwitchFailure> {
        self.calls.lock().unwrap().push(SwitchPortCall::Read);
        Ok(self.authority.clone())
    }

    async fn change(
        &self,
        command: cma_platform::runtime_switches::AuthorizedChange,
    ) -> Result<cma_platform::runtime_switches::ChangeResult, SwitchFailure> {
        self.calls
            .lock()
            .unwrap()
            .push(SwitchPortCall::Change(command));
        Err(SwitchFailure::Unavailable)
    }

    async fn receipt(&self, id: ChangeId) -> Result<Option<ChangeReceipt>, SwitchFailure> {
        self.calls.lock().unwrap().push(SwitchPortCall::Receipt(id));
        Err(SwitchFailure::Unavailable)
    }

    async fn history(
        &self,
        _: Uuid,
        _: Revision,
        _: u32,
    ) -> Result<Vec<ChangeReceipt>, SwitchFailure> {
        panic!("unexpected history lookup")
    }
}

#[tokio::test]
async fn runtime_switch_write_checks_precede_the_store_call() {
    use cma_platform::runtime_switches::{RuntimeSwitchService, StoredSwitches};
    use cma_runtime_policy::{RegistryV1, Scope, SnapshotCell};

    let epoch = Uuid::from_u128(1);
    let scope = Scope::AgentManager;
    let store = Arc::new(SwitchPortProbe {
        authority: StoredSwitches {
            version: SnapshotVersion::v1(epoch, Revision::ZERO),
            overrides: SwitchValues::default(),
        },
        calls: Mutex::new(Vec::new()),
    });
    let disabled =
        RuntimeSwitchService::new(store.clone(), Arc::new(SnapshotCell::platform(scope)));
    let environment = RuntimeSwitchService::new(
        store.clone(),
        Arc::new(SnapshotCell::environment(scope, RegistryV1::defaults(scope)).unwrap()),
    )
    .with_writes_enabled(true);
    let operator = Caller::new(
        SubjectId::new("switch-operator"),
        Authorization::new([Capability::ConfigurePlatform]),
    );
    let unprivileged = Caller::new(SubjectId::new("switch-reader"), Authorization::none());
    let command = ChangeCommand {
        expected_epoch: epoch,
        expected_revision: Revision::ZERO,
        operation_id: Uuid::from_u128(2),
        set: [(RuntimeSwitchKey::SilentSignIn, true)]
            .into_iter()
            .collect(),
        reset_keys: vec![],
        reason_code: ReasonCode::Configure,
        issue_number: None,
    };
    let invalid = ChangeCommand {
        operation_id: Uuid::nil(),
        ..command.clone()
    };
    assert_eq!(
        disabled.change(&unprivileged, invalid.clone()).await,
        Err(SwitchFailure::Forbidden)
    );
    assert_eq!(
        disabled.change(&operator, invalid).await,
        Err(SwitchFailure::InvalidChange)
    );
    for service in [&disabled, &environment] {
        assert_eq!(
            service.change(&operator, command.clone()).await,
            Err(SwitchFailure::WritesDisabled)
        );
    }
    assert!(store.calls.lock().unwrap().is_empty());

    assert_eq!(
        disabled
            .with_writes_enabled(true)
            .change(&operator, command.clone())
            .await,
        Err(SwitchFailure::Unavailable)
    );
    let calls = store.calls.lock().unwrap();
    let [SwitchPortCall::Change(authorized)] = calls.as_slice() else {
        panic!("expected one change call, got {calls:?}");
    };
    assert_eq!(authorized.command(), &command);
    assert_eq!(authorized.actor(), &operator.subject);
}

#[tokio::test]
async fn runtime_switch_receipt_checks_before_calling_the_store() {
    use cma_platform::runtime_switches::{RuntimeSwitchService, StoredSwitches};
    use cma_runtime_policy::{RegistryV1, Scope, SnapshotCell};

    let scope = Scope::AgentManager;
    let epoch = Uuid::from_u128(13);
    let store = Arc::new(SwitchPortProbe {
        authority: StoredSwitches {
            version: SnapshotVersion::v1(epoch, Revision::ZERO),
            overrides: SwitchValues::default(),
        },
        calls: Mutex::new(Vec::new()),
    });
    let service = RuntimeSwitchService::new(
        store.clone(),
        Arc::new(SnapshotCell::environment(scope, RegistryV1::defaults(scope)).unwrap()),
    );
    let operator = Caller::new(
        SubjectId::new("switch-operator"),
        Authorization::new([Capability::ConfigurePlatform]),
    );
    let reader = Caller::new(
        SubjectId::new("switch-reader"),
        Authorization::new([Capability::ReadActivityLog]),
    );
    let valid = ChangeId {
        epoch,
        operation_id: Uuid::from_u128(15),
    };
    for invalid in [
        ChangeId {
            epoch: Uuid::nil(),
            ..valid
        },
        ChangeId {
            operation_id: Uuid::nil(),
            ..valid
        },
    ] {
        assert_eq!(
            service.receipt(&reader, invalid).await,
            Err(SwitchFailure::Forbidden)
        );
        assert_eq!(
            service.receipt(&operator, invalid).await,
            Err(SwitchFailure::InvalidChange)
        );
    }
    assert_eq!(
        service.receipt(&reader, valid).await,
        Err(SwitchFailure::Forbidden)
    );
    assert!(store.calls.lock().unwrap().is_empty());

    assert_eq!(
        service.receipt(&operator, valid).await,
        Err(SwitchFailure::Unavailable)
    );
    assert_eq!(
        *store.calls.lock().unwrap(),
        [SwitchPortCall::Receipt(valid)]
    );
}

#[tokio::test]
async fn runtime_switch_read_uses_only_matching_authority_overrides() {
    use cma_platform::runtime_switches::{RuntimeSwitchService, StoredSwitches};
    use cma_runtime_policy::{Freshness, RegistryV1, RuntimePolicyReader, Scope, SnapshotCell};
    use std::time::{Duration, Instant};

    let epoch = Uuid::from_u128(1);
    let scope = Scope::AgentManager;
    let old = StoredSwitches {
        version: SnapshotVersion::v1(epoch, Revision::ZERO),
        overrides: [(RuntimeSwitchKey::SilentSignIn, true)]
            .into_iter()
            .collect(),
    };
    let latest = StoredSwitches {
        version: SnapshotVersion::v1(epoch, Revision::new(1).unwrap()),
        overrides: SwitchValues::default(),
    };
    let operator = Caller::new(
        SubjectId::new("switch-operator"),
        Authorization::new([Capability::ConfigurePlatform]),
    );
    let unprivileged = Caller::new(SubjectId::new("switch-reader"), Authorization::none());
    let store = Arc::new(SwitchPortProbe {
        authority: old.clone(),
        calls: Mutex::new(Vec::new()),
    });
    let environment = RuntimeSwitchService::new(
        store.clone(),
        Arc::new(SnapshotCell::environment(scope, RegistryV1::defaults(scope)).unwrap()),
    )
    .with_writes_enabled(true);
    let status = environment.read(&operator).await.unwrap();
    assert_eq!(status.overrides, None);
    assert!(!status.editable);

    let cell = Arc::new(SnapshotCell::platform(scope));
    let service = RuntimeSwitchService::new(store.clone(), cell.clone()).with_writes_enabled(true);
    assert!(matches!(
        service.read(&unprivileged).await,
        Err(SwitchFailure::Forbidden)
    ));
    assert!(store.calls.lock().unwrap().is_empty());
    let status = service.read(&operator).await.unwrap();
    assert_eq!(status.policy.version(), Some(&old.version));
    assert_eq!(status.overrides, Some(old.overrides.clone()));
    assert!(status.editable);

    cell.install(latest.snapshot().unwrap(), Instant::now(), Duration::ZERO)
        .unwrap();
    let status = service.read(&operator).await.unwrap();
    assert_eq!(status.policy.version(), Some(&latest.version));
    assert_eq!(status.overrides, None);
    assert!(!status.editable);
    assert_eq!(
        *store.calls.lock().unwrap(),
        [SwitchPortCall::Read, SwitchPortCall::Read]
    );

    let wrong_epoch = Arc::new(SwitchPortProbe {
        authority: StoredSwitches {
            version: SnapshotVersion::v1(Uuid::from_u128(8), Revision::new(2).unwrap()),
            ..latest.clone()
        },
        calls: Mutex::new(Vec::new()),
    });
    let service = RuntimeSwitchService::new(wrong_epoch.clone(), cell.clone());
    assert!(matches!(
        service.read(&operator).await,
        Err(SwitchFailure::Malformed)
    ));
    assert_eq!(*wrong_epoch.calls.lock().unwrap(), [SwitchPortCall::Read]);
    let installed = cell.for_operation(Instant::now());
    assert_eq!(installed.version(), Some(&latest.version));
    assert_eq!(installed.freshness(), Freshness::Stale);
}

#[test]
fn runtime_switch_receipt_rejects_incorrect_effective_values() {
    let epoch = Uuid::from_u128(1);
    let change = ChangeReceipt {
        id: ChangeId {
            epoch,
            operation_id: Uuid::from_u128(2),
        },
        version: SnapshotVersion::v1(epoch, Revision::new(1).unwrap()),
        actor: SubjectId::new("operator-a"),
        committed_at_ms: 14,
        reason_code: ReasonCode::Configure,
        issue_number: None,
        diff: vec![BooleanDiff {
            key: RuntimeSwitchKey::SilentSignIn,
            before_override: Some(true),
            after_override: None,
            before_effective: true,
            after_effective: false,
        }],
    };
    let digest = "a".repeat(64);
    let row = receipt_document(&change, &digest).unwrap();
    assert_eq!(
        row.get_str("_id").unwrap(),
        "00000000-0000-0000-0000-000000000001:00000000-0000-0000-0000-000000000002"
    );
    assert_eq!(
        *row.get_datetime("committed_at").unwrap(),
        DateTime::from_millis(14)
    );
    assert_eq!(row.get_i64("revision").unwrap(), 1);
    assert_eq!(receipt(row).unwrap(), (digest.clone(), change.clone()));
    let mixed_case = "0123456789ABCDEF0123456789abcdef".repeat(2);
    assert_eq!(
        receipt(receipt_document(&change, &mixed_case).unwrap()),
        Ok((mixed_case, change.clone()))
    );
    for malformed in [
        "a".repeat(63),
        "f".repeat(65),
        format!("{}g", "0".repeat(63)),
        format!("{}é", "0".repeat(62)),
    ] {
        assert_eq!(
            receipt(receipt_document(&change, &malformed).unwrap()),
            Err(SwitchFailure::Malformed)
        );
    }
    let mut invalid = change;
    invalid.diff[0].after_effective = true;
    assert_eq!(
        receipt(receipt_document(&invalid, &digest).unwrap()),
        Err(SwitchFailure::Malformed)
    );
}

#[test]
fn runtime_switch_receipt_preserves_order_and_rejects_invalid_envelopes() {
    let epoch = Uuid::from_u128(1);
    let operation_id = Uuid::from_u128(0xabcd);
    let diff = |key| BooleanDiff {
        key,
        before_override: Some(true),
        after_override: None,
        before_effective: true,
        after_effective: false,
    };
    let mut change = ChangeReceipt {
        id: ChangeId {
            epoch,
            operation_id,
        },
        version: SnapshotVersion::v1(epoch, Revision::ZERO),
        actor: SubjectId::new("operator"),
        committed_at_ms: 0,
        reason_code: ReasonCode::Configure,
        issue_number: None,
        diff: vec![
            diff(RuntimeSwitchKey::ActivityReadSampling),
            diff(RuntimeSwitchKey::SilentSignIn),
        ],
    };
    let digest = "0".repeat(64);
    let correct = receipt_document(&change, &digest).unwrap();
    assert_eq!(
        receipt(correct.clone()),
        Ok((digest.clone(), change.clone()))
    );

    let mut uppercase = correct.clone();
    uppercase.insert("operation_id", operation_id.to_string().to_uppercase());
    assert_eq!(receipt(uppercase), Err(SwitchFailure::Malformed));
    let mut nil = correct.clone();
    nil.insert("operation_id", Uuid::nil().to_string());
    assert_eq!(receipt(nil), Err(SwitchFailure::Malformed));
    let mut wrong_id = correct.clone();
    wrong_id.insert("_id", "other");
    assert_eq!(receipt(wrong_id), Err(SwitchFailure::Malformed));
    let mut negative_time = correct.clone();
    negative_time.insert("committed_at", DateTime::from_millis(-1));
    assert_eq!(receipt(negative_time), Err(SwitchFailure::Malformed));
    let mut negative_revision = correct.clone();
    negative_revision.insert("revision", -1_i64);
    assert_eq!(receipt(negative_revision), Err(SwitchFailure::Malformed));
    for field in ["document_schema_version", "registry_version"] {
        for value in [-1_i32, 65_536] {
            let mut wrong_version = correct.clone();
            wrong_version.insert(field, value);
            assert_eq!(receipt(wrong_version), Err(SwitchFailure::Malformed));
        }
    }

    change.diff.swap(0, 1);
    assert_eq!(
        receipt(receipt_document(&change, &digest).unwrap()),
        Err(SwitchFailure::Malformed)
    );
    change.diff[1] = change.diff[0].clone();
    assert_eq!(
        receipt(receipt_document(&change, &digest).unwrap()),
        Err(SwitchFailure::Malformed)
    );
    change.diff.clear();
    assert_eq!(
        receipt(receipt_document(&change, &digest).unwrap()),
        Err(SwitchFailure::Malformed)
    );
}

#[tokio::test]
async fn runtime_switch_history_checks_before_calling_the_store() {
    use cma_platform::runtime_switches::{
        AuthorizedChange, ChangeResult, RuntimeSwitchService, RuntimeSwitchStore, StoredSwitches,
    };
    use cma_runtime_policy::{Scope, SnapshotCell};

    #[derive(Default)]
    struct HistoryStore(Mutex<Vec<(Uuid, Revision, u32)>>);

    #[async_trait::async_trait]
    impl RuntimeSwitchStore for HistoryStore {
        async fn read(&self) -> Result<StoredSwitches, SwitchFailure> {
            panic!("history called read")
        }

        async fn change(&self, _: AuthorizedChange) -> Result<ChangeResult, SwitchFailure> {
            panic!("history called change")
        }

        async fn receipt(&self, _: ChangeId) -> Result<Option<ChangeReceipt>, SwitchFailure> {
            panic!("history called receipt")
        }

        async fn history(
            &self,
            epoch: Uuid,
            after: Revision,
            limit: u32,
        ) -> Result<Vec<ChangeReceipt>, SwitchFailure> {
            self.0.lock().unwrap().push((epoch, after, limit));
            Err(SwitchFailure::Unavailable)
        }
    }

    let store = Arc::new(HistoryStore::default());
    let service = RuntimeSwitchService::new(
        store.clone(),
        Arc::new(SnapshotCell::platform(Scope::AgentManager)),
    );
    let caller =
        |capabilities| Caller::new(SubjectId::new("operator"), Authorization::new(capabilities));
    let epoch = Uuid::from_u128(39);
    let after = Revision::new(5).unwrap();
    for capability in [Capability::ConfigurePlatform, Capability::ReadActivityLog] {
        let incomplete = caller([capability, capability]);
        assert_eq!(
            service.history(&incomplete, epoch, after, 17).await,
            Err(SwitchFailure::Forbidden)
        );
        assert_eq!(
            service.history(&incomplete, Uuid::nil(), after, 0).await,
            Err(SwitchFailure::Forbidden)
        );
    }
    let operator = caller([Capability::ConfigurePlatform, Capability::ReadActivityLog]);
    for (requested_epoch, limit) in [(Uuid::nil(), 17), (epoch, 0), (epoch, 101)] {
        assert_eq!(
            service
                .history(&operator, requested_epoch, after, limit)
                .await,
            Err(SwitchFailure::InvalidChange)
        );
    }
    assert!(store.0.lock().unwrap().is_empty());
    assert_eq!(
        service.history(&operator, epoch, after, 17).await,
        Err(SwitchFailure::Unavailable)
    );
    assert_eq!(*store.0.lock().unwrap(), [(epoch, after, 17)]);
}

#[cfg(unix)]
#[tokio::test]
async fn scanner_version_requires_a_successful_pinned_binary_response() {
    use cma_platform::profiles::{EnvironmentVariable, PublicValueScanError, PublicValueScanner};
    use cma_platform::secret_scanner::GitleaksScanner;
    use std::{fs, os::unix::fs::PermissionsExt};

    let root = std::env::temp_dir().join(format!("cma-platform-test-{}", Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    let path = root.join("scanner");
    let vars = [EnvironmentVariable {
        name: "MODE".into(),
        value: "test".into(),
    }];
    let mut results = Vec::new();
    for (version, status) in [("8.30.1", 0), ("8.30.0", 0), ("8.30.1", 1)] {
        fs::write(&path, format!("#!/bin/sh\nif [ \"$1\" = version ]; then printf ' {version}\\n'; exit {status}; fi\n/bin/cat >/dev/null\nprintf '[]'\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        results.push(GitleaksScanner::new(path.clone()).scan(&vars).await);
    }
    fs::remove_dir_all(root).unwrap();
    assert_eq!(
        results,
        [
            Ok(()),
            Err(PublicValueScanError::Unavailable),
            Err(PublicValueScanError::Unavailable)
        ]
    );
}

#[tokio::test]
async fn sample_scanner_ignores_empty_patterns_and_reports_the_first_matching_variable() {
    use cma_platform::profiles::{
        EnvironmentVariable, PublicValueScanError, PublicValueScanner, PublicValueTestScanner,
    };

    let values = [
        EnvironmentVariable {
            name: "SAFE".into(),
            value: "marker in lowercase".into(),
        },
        EnvironmentVariable {
            name: "FIRST".into(),
            value: "contains-MARKER".into(),
        },
        EnvironmentVariable {
            name: "SECOND".into(),
            value: "MARKER again".into(),
        },
    ];
    let scanner = PublicValueTestScanner([String::new(), "MARKER".into()]);
    assert_eq!(
        scanner.scan(&values).await,
        Err(PublicValueScanError::Secret {
            variable: "FIRST".into()
        })
    );
    assert_eq!(scanner.scan(&values[..1]).await, Ok(()));
    assert_eq!(PublicValueTestScanner([]).scan(&values).await, Ok(()));
}

fn private_reference_workspace(owner: &str) -> cma_platform::profiles::WorkspaceProfile {
    serde_json::from_value(serde_json::json!({
        "id": "wkp_source",
        "owner": owner,
        "name": "Research",
        "description": "",
        "visibility": "private",
        "draft": {"location": {"type": "directory", "name": "research"}, "name": "research"},
        "draft_version": 1,
        "created_at": "2026-01-02T03:04:05Z",
        "updated_at": "2026-01-02T03:04:05Z"
    }))
    .unwrap()
}

#[test]
fn profile_reference_identity_precedes_digest_validation() {
    use cma_platform::profiles::{
        references::{
            verify_agent_revision, verify_workspace_revision, workspace_evidence_matches,
        },
        AgentProfile, AgentProfileRef, ProfileStoreError, WorkspaceProfileRef,
    };
    use cma_types::WorkspaceProfileId;

    let agent: AgentProfile = serde_json::from_value(serde_json::json!({
        "id": "agp_source",
        "owner": "publisher",
        "name": "Research",
        "description": "",
        "visibility": "private",
        "draft": {"thinking_effort": "high", "permission_level": "guarded"},
        "draft_version": 1,
        "created_at": "2026-01-02T03:04:05Z",
        "updated_at": "2026-01-02T03:04:05Z"
    }))
    .unwrap();

    let time = "2026-01-02T03:04:05Z";
    let mut workspace = private_reference_workspace("publisher");
    let mut workspace_row = workspace.publish(2, time.into()).unwrap();
    let mut agent_row = agent.publish(2, time.into()).unwrap();
    let agent_pin = AgentProfileRef::new(agent.id.clone(), 2);
    let workspace_pin = WorkspaceProfileRef::new(workspace.id.clone(), 2);

    assert_eq!(verify_agent_revision(&agent_pin, &agent_row), Ok(()));
    assert_eq!(
        verify_workspace_revision(&workspace_pin, &workspace_row),
        Ok(())
    );

    agent_row.digest = "damaged".into();
    workspace_row.digest = "damaged".into();
    let corrupt = ProfileStoreError::Corrupt("profile reference digest disagrees".into());
    assert_eq!(
        verify_agent_revision(&agent_pin, &agent_row),
        Err(corrupt.clone())
    );
    assert_eq!(
        verify_workspace_revision(&workspace_pin, &workspace_row),
        Err(corrupt)
    );

    agent_row.revision = 3;
    workspace_row.profile_id = WorkspaceProfileId("wkp_other".into());
    assert_eq!(
        verify_agent_revision(&agent_pin, &agent_row),
        Err(ProfileStoreError::ReferenceUnavailable)
    );
    assert_eq!(
        verify_workspace_revision(&workspace_pin, &workspace_row),
        Err(ProfileStoreError::ReferenceUnavailable)
    );

    let fork = WorkspaceProfileId("wkp_forked_from".into());
    workspace.forked_from = Some(WorkspaceProfileRef::new(fork.clone(), 7));
    assert!(workspace_evidence_matches(&workspace, &workspace.id, 9));
    assert!(workspace_evidence_matches(&workspace, &fork, 7));
    assert!(!workspace_evidence_matches(&workspace, &fork, 8));
    assert!(!workspace_evidence_matches(
        &workspace,
        &workspace_row.profile_id,
        7
    ));
}

#[tokio::test]
async fn profile_reference_reads_stop_at_visibility_and_repeated_cursors() {
    use cma_platform::profiles::{
        references::{validate_agent_references, validate_workspace_references},
        InMemoryProfileStore, ProfilePage, ProfilePageRequest, ProfileStoreError, WorkspaceProfile,
        WorkspaceProfileRef, WorkspaceProfileRevision, WorkspaceProfileStore,
    };
    use cma_types::WorkspaceProfileId;

    #[derive(Debug, PartialEq, Eq)]
    enum ReadCall {
        Profile(WorkspaceProfileId),
        Revision(WorkspaceProfileId, u32),
        Page(WorkspaceProfileId, u16, Option<String>),
    }

    struct RecordingWorkspaces {
        profile: WorkspaceProfile,
        row: WorkspaceProfileRevision,
        calls: Mutex<Vec<ReadCall>>,
    }

    #[async_trait::async_trait]
    impl WorkspaceProfileStore for RecordingWorkspaces {
        async fn create_workspace_profile(
            &self,
            _profile: WorkspaceProfile,
        ) -> Result<(), ProfileStoreError> {
            unreachable!("reference validation cannot create a profile")
        }

        async fn workspace_profile(
            &self,
            id: &WorkspaceProfileId,
        ) -> Result<Option<WorkspaceProfile>, ProfileStoreError> {
            self.calls
                .lock()
                .unwrap()
                .push(ReadCall::Profile(id.clone()));
            Ok(Some(self.profile.clone()))
        }

        async fn save_workspace_draft(
            &self,
            _expected_draft_version: u64,
            _profile: WorkspaceProfile,
        ) -> Result<(), ProfileStoreError> {
            unreachable!("reference validation cannot save a draft")
        }

        async fn publish_workspace_profile(
            &self,
            _id: &WorkspaceProfileId,
            _expected_draft_version: u64,
            _published_at: String,
        ) -> Result<WorkspaceProfileRevision, ProfileStoreError> {
            unreachable!("reference validation cannot publish a revision")
        }

        async fn workspace_profile_revision(
            &self,
            id: &WorkspaceProfileId,
            revision: u32,
        ) -> Result<Option<WorkspaceProfileRevision>, ProfileStoreError> {
            self.calls
                .lock()
                .unwrap()
                .push(ReadCall::Revision(id.clone(), revision));
            Ok(Some(self.row.clone()))
        }

        async fn list_workspace_profile_revisions(
            &self,
            id: &WorkspaceProfileId,
            page: &ProfilePageRequest,
        ) -> Result<ProfilePage<WorkspaceProfileRevision>, ProfileStoreError> {
            let mut calls = self.calls.lock().unwrap();
            assert!(calls.len() < 3, "repeated cursor caused another read");
            calls.push(ReadCall::Page(id.clone(), page.limit, page.cursor.clone()));
            Ok(ProfilePage {
                items: Vec::new(),
                next: Some("repeat".to_string()),
            })
        }

        async fn list_workspace_profiles(
            &self,
            _owner: Option<&SubjectId>,
            _public_only: bool,
            _page: &ProfilePageRequest,
        ) -> Result<ProfilePage<WorkspaceProfile>, ProfileStoreError> {
            unreachable!("reference validation reads an exact profile")
        }

        async fn retire_workspace_profile(
            &self,
            _id: &WorkspaceProfileId,
            _owner: &SubjectId,
            _retired_at: String,
        ) -> Result<(), ProfileStoreError> {
            unreachable!("reference validation cannot retire a profile")
        }
    }

    let profile = private_reference_workspace("publisher");
    let id = profile.id.clone();
    let mut row = profile.publish(2, "2026-01-02T03:04:05Z".into()).unwrap();
    row.revision = 3;
    row.digest = "damaged".into();
    let workspaces = RecordingWorkspaces {
        profile,
        row,
        calls: Mutex::default(),
    };
    let other = InMemoryProfileStore::default();
    let pin = [WorkspaceProfileRef::new(id.clone(), 2)];

    let denied =
        validate_workspace_references(&workspaces, &other, &SubjectId::new("other"), None, &pin)
            .await
            .unwrap_err();
    assert_eq!(denied.index, Some(0));
    assert_eq!(denied.error, ProfileStoreError::ReferenceUnavailable);
    assert_eq!(
        std::mem::take(&mut *workspaces.calls.lock().unwrap()),
        [ReadCall::Profile(id.clone())]
    );

    let publisher = SubjectId::new("publisher");
    let corrupt = validate_workspace_references(&workspaces, &other, &publisher, None, &pin)
        .await
        .unwrap_err();
    assert_eq!(corrupt.index, Some(0));
    assert_eq!(corrupt.error, ProfileStoreError::ReferenceUnavailable);
    assert_eq!(
        std::mem::take(&mut *workspaces.calls.lock().unwrap()),
        [
            ReadCall::Profile(id.clone()),
            ReadCall::Revision(id.clone(), 2)
        ]
    );

    let looped = validate_agent_references(&other, &workspaces, &publisher, Some(&id), &[])
        .await
        .unwrap_err();
    assert_eq!(looped.index, None);
    assert_eq!(
        looped.error,
        ProfileStoreError::Corrupt("profile revision cursor repeated".into())
    );
    assert_eq!(
        *workspaces.calls.lock().unwrap(),
        [
            ReadCall::Profile(id.clone()),
            ReadCall::Page(id.clone(), 200, None),
            ReadCall::Page(id, 200, Some("repeat".to_string())),
        ]
    );
}

#[tokio::test]
async fn marketplace_fork_checks_rollout_before_calling_the_store() {
    use cma_platform::profiles::{
        ForkedProfile, MarketplaceEntry, MarketplaceError, MarketplaceLocator, MarketplacePage,
        MarketplaceQuery, MarketplaceService, MarketplaceStore, ProfileCapacityBounds,
        ProfileVisibility, PublicValueScanner,
    };
    use cma_types::WorkspaceProfileId;

    #[derive(Default)]
    struct RecordingMarketplace(Mutex<Vec<(SubjectId, MarketplaceLocator, u32, String)>>);

    #[async_trait::async_trait]
    impl MarketplaceStore for RecordingMarketplace {
        async fn list_marketplace(
            &self,
            _query: &MarketplaceQuery,
        ) -> Result<MarketplacePage, MarketplaceError> {
            unreachable!("fork does not list profiles");
        }

        async fn read_marketplace(
            &self,
            _locator: &MarketplaceLocator,
        ) -> Result<MarketplaceEntry, MarketplaceError> {
            unreachable!("fork delegates the exact locator and revision");
        }

        async fn set_profile_visibility(
            &self,
            _owner: &SubjectId,
            _locator: &MarketplaceLocator,
            _visibility: ProfileVisibility,
            _updated_at: String,
            _bounds: ProfileCapacityBounds,
            _scanner: &dyn PublicValueScanner,
        ) -> Result<(), MarketplaceError> {
            unreachable!("fork never changes source visibility");
        }

        async fn fork_profile(
            &self,
            owner: &SubjectId,
            locator: &MarketplaceLocator,
            revision: u32,
            now: String,
        ) -> Result<ForkedProfile, MarketplaceError> {
            self.0
                .lock()
                .unwrap()
                .push((owner.clone(), locator.clone(), revision, now));
            Err(MarketplaceError::Unpublished)
        }
    }

    let store = Arc::new(RecordingMarketplace::default());
    let locator = MarketplaceLocator::Workspace(WorkspaceProfileId("wkp_source".into()));
    let owner = SubjectId::new("consumer");
    let time = String::from("2026-01-02T03:04:05Z");
    let disabled = MarketplaceService::new(store.clone(), false);
    assert!(matches!(
        disabled.list(&MarketplaceQuery::default()).await,
        Err(MarketplaceError::Disabled)
    ));
    assert!(matches!(
        disabled.read(&locator).await,
        Err(MarketplaceError::Disabled)
    ));
    assert_eq!(
        disabled.fork(&owner, &locator, 7, time.clone()).await,
        Err(MarketplaceError::Disabled)
    );
    assert!(store.0.lock().unwrap().is_empty());

    let enabled = MarketplaceService::new(store.clone(), true);
    assert_eq!(
        enabled.fork(&owner, &locator, 7, time.clone()).await,
        Err(MarketplaceError::Unpublished)
    );
    assert_eq!(*store.0.lock().unwrap(), [(owner, locator, 7, time)]);
}

#[tokio::test]
async fn marketplace_includes_only_public_unretired_profiles() {
    use cma_platform::profiles::{
        AgentProfile, AgentProfileStore, InMemoryProfileStore, MarketplaceQuery, MarketplaceStore,
    };
    use cma_types::AgentProfileId;

    let store = InMemoryProfileStore::default();
    let first: AgentProfile = serde_json::from_value(serde_json::json!({
        "id": "agp_fixture",
        "owner": "publisher",
        "name": "Research",
        "description": "",
        "visibility": "public",
        "draft": {"thinking_effort": "high", "permission_level": "guarded"},
        "draft_version": 1,
        "created_at": "2026-01-02T03:04:05Z",
        "updated_at": "2026-01-02T03:04:05Z"
    }))
    .unwrap();
    let mut private = first.clone();
    private.id = AgentProfileId("agp_private".into());
    private.visibility = cma_platform::profiles::ProfileVisibility::Private;
    for profile in [&first, &private] {
        store.create_agent_profile(profile.clone()).await.unwrap();
        store
            .publish_agent_profile(&profile.id, 1, "2026-01-02T03:04:05Z".into())
            .await
            .unwrap();
    }
    let page = store
        .list_marketplace(&MarketplaceQuery::default())
        .await
        .unwrap();
    assert_eq!(
        page.items
            .iter()
            .map(|row| row.id.as_str())
            .collect::<Vec<_>>(),
        ["agp_fixture"]
    );
    store
        .retire_agent_profile(&first.id, &first.owner, "2026-01-03T03:04:05Z".into())
        .await
        .unwrap();
    let page = store
        .list_marketplace(&MarketplaceQuery::default())
        .await
        .unwrap();
    assert!(page.items.is_empty());
    assert_eq!(page.next, None);
}

#[tokio::test]
async fn profile_pagination_preserves_bounds_and_cursor_precedence() {
    use cma_platform::profiles::{
        AgentProfile, AgentProfileStore, InMemoryProfileStore, ProfileError, ProfilePageRequest,
        ProfileStoreError,
    };

    let store = InMemoryProfileStore::default();
    let profile: AgentProfile = serde_json::from_value(serde_json::json!({
        "id": "agp_page_fixture",
        "owner": "publisher",
        "name": "Research",
        "description": "",
        "visibility": "private",
        "draft": {"thinking_effort": "high", "permission_level": "guarded"},
        "draft_version": 1,
        "created_at": "2026-01-02T03:04:05Z",
        "updated_at": "2026-01-02T03:04:05Z"
    }))
    .unwrap();
    store.create_agent_profile(profile.clone()).await.unwrap();
    for at in ["2026-01-02T03:04:05Z", "2026-01-03T03:04:05Z"] {
        store
            .publish_agent_profile(&profile.id, 1, at.into())
            .await
            .unwrap();
    }

    let invalid_limit = ProfileStoreError::Validation(ProfileError::new("invalid_page", "limit"));
    for limit in [0, 201] {
        let request = ProfilePageRequest {
            limit,
            cursor: Some("bad".into()),
        };
        assert_eq!(
            store.list_agent_profiles(None, false, &request).await,
            Err(invalid_limit.clone())
        );
        assert_eq!(
            store
                .list_agent_profile_revisions(&profile.id, &request)
                .await,
            Err(invalid_limit.clone())
        );
    }
    let malformed_cursor = ProfilePageRequest {
        limit: 200,
        cursor: Some("bad".into()),
    };
    assert_eq!(
        store
            .list_agent_profile_revisions(&profile.id, &malformed_cursor)
            .await,
        Err(ProfileStoreError::Validation(ProfileError::new(
            "invalid_page",
            "cursor"
        )))
    );

    let mut request = ProfilePageRequest {
        limit: 1,
        cursor: None,
    };
    let only_profile = store
        .list_agent_profiles(None, false, &request)
        .await
        .unwrap();
    assert_eq!(
        only_profile.items.as_slice(),
        std::slice::from_ref(&profile)
    );
    assert_eq!(only_profile.next, None);

    let first = store
        .list_agent_profile_revisions(&profile.id, &request)
        .await
        .unwrap();
    assert_eq!(
        first
            .items
            .iter()
            .map(|row| row.revision)
            .collect::<Vec<_>>(),
        [2]
    );
    assert_eq!(first.next.as_deref(), Some("2"));
    request.cursor = first.next;
    let second = store
        .list_agent_profile_revisions(&profile.id, &request)
        .await
        .unwrap();
    assert_eq!(
        second
            .items
            .iter()
            .map(|row| row.revision)
            .collect::<Vec<_>>(),
        [1]
    );
    assert_eq!(second.next, None);

    request.limit = 2;
    request.cursor = None;
    let exact = store
        .list_agent_profile_revisions(&profile.id, &request)
        .await
        .unwrap();
    assert_eq!(
        exact
            .items
            .iter()
            .map(|row| row.revision)
            .collect::<Vec<_>>(),
        [2, 1]
    );
    assert_eq!(exact.next, None);

    request.cursor = Some("1".into());
    let exhausted = store
        .list_agent_profile_revisions(&profile.id, &request)
        .await
        .unwrap();
    assert!(exhausted.items.is_empty());
    assert_eq!(exhausted.next, None);

    let other = AgentProfile {
        id: cma_types::AgentProfileId("agp_other_page_fixture".into()),
        name: "Other profile".into(),
        ..profile
    };
    store.create_agent_profile(other.clone()).await.unwrap();
    let first_other = store
        .publish_agent_profile(&other.id, 1, "2026-01-04T03:04:05Z".into())
        .await
        .unwrap();
    assert_eq!(first_other.revision, 1);
}

#[tokio::test]
async fn draft_saves_require_the_next_version_and_refuse_overflow() {
    use cma_platform::profiles::{
        AgentProfile, AgentProfileStore, InMemoryProfileStore, ProfileStoreError,
    };

    let store = InMemoryProfileStore::default();
    let original: AgentProfile = serde_json::from_value(serde_json::json!({
        "id": "agp_draft_version",
        "owner": "publisher",
        "name": "Research",
        "description": "",
        "visibility": "private",
        "draft": {"thinking_effort": "high", "permission_level": "guarded"},
        "draft_version": u64::MAX - 1,
        "created_at": "2026-01-02T03:04:05Z",
        "updated_at": "2026-01-02T03:04:05Z"
    }))
    .unwrap();
    store.create_agent_profile(original.clone()).await.unwrap();
    for expected in [u64::MAX - 2, u64::MAX - 1] {
        assert_eq!(
            store.save_agent_draft(expected, original.clone()).await,
            Err(ProfileStoreError::Conflict)
        );
    }
    assert_eq!(
        store.agent_profile(&original.id).await.unwrap(),
        Some(original.clone())
    );

    let mut last = original;
    last.draft_version = u64::MAX;
    store
        .save_agent_draft(u64::MAX - 1, last.clone())
        .await
        .unwrap();
    let mut wrapped = last.clone();
    wrapped.draft_version = 0;
    assert_eq!(
        store.save_agent_draft(u64::MAX, wrapped).await,
        Err(ProfileStoreError::Conflict)
    );
    assert_eq!(store.agent_profile(&last.id).await.unwrap(), Some(last));
}

#[test]
fn profile_metadata_limits_utf8_bytes_and_prioritizes_name() {
    use cma_platform::profiles::{AgentProfile, ProfileError};

    let mut profile: AgentProfile = serde_json::from_value(serde_json::json!({
        "id": "agp_metadata",
        "owner": "publisher",
        "name": "Research",
        "description": "",
        "visibility": "private",
        "draft": {"thinking_effort": "high", "permission_level": "guarded"},
        "draft_version": 1,
        "created_at": "2026-01-02T03:04:05Z",
        "updated_at": "2026-01-02T03:04:05Z"
    }))
    .unwrap();

    profile.name = "く".repeat(26) + "ab";
    profile.description = "é".repeat(1000);
    assert_eq!(profile.validate(), Ok(()));

    profile.name.push('c');
    profile.description.push('x');
    assert_eq!(
        profile.validate(),
        Err(ProfileError::new("invalid_name", "name"))
    );
    profile.name = "\u{2003}\u{3000}".into();
    assert_eq!(
        profile.validate(),
        Err(ProfileError::new("invalid_name", "name"))
    );
    profile.name = "Research".into();
    assert_eq!(
        profile.validate(),
        Err(ProfileError::new("description_too_long", "description"))
    );
    profile.description.clear();
    assert_eq!(profile.validate(), Ok(()));
}

#[test]
fn publication_summaries_preserve_each_revision_field() {
    use cma_platform::profiles::{
        store::PublishedProfileSummary, AgentProfileRevision, SandboxProfileRevision,
        WorkspaceProfileRevision,
    };

    let agent: AgentProfileRevision = serde_json::from_value(serde_json::json!({
        "profile_id": "agp_summary",
        "revision": 3,
        "content": {"thinking_effort": "high", "permission_level": "guarded"},
        "digest": "agent-digest",
        "published_at": "2026-01-02T03:04:05Z"
    }))
    .unwrap();
    let workspace: WorkspaceProfileRevision = serde_json::from_value(serde_json::json!({
        "profile_id": "wsp_summary",
        "revision": 5,
        "content": {"name": "Research", "location": {"type": "directory", "name": "research"}},
        "digest": "workspace-digest",
        "published_at": "2026-01-03T04:05:06Z"
    }))
    .unwrap();
    let sandbox: SandboxProfileRevision = serde_json::from_value(serde_json::json!({
        "profile_id": "sbp_summary",
        "revision": 7,
        "content": {"cpu_millis": 1000, "memory_mib": 1024, "agent_provider": "codex",
            "model_access": "chronoai_managed", "max_workspaces": 1, "max_agents_per_workspace": 1},
        "digest": "sandbox-digest",
        "published_at": "2026-01-04T05:06:07Z"
    }))
    .unwrap();

    for (summary, revision, digest, published_at) in [
        (
            PublishedProfileSummary::from(&agent),
            3,
            "agent-digest",
            "2026-01-02T03:04:05Z",
        ),
        (
            PublishedProfileSummary::from(&workspace),
            5,
            "workspace-digest",
            "2026-01-03T04:05:06Z",
        ),
        (
            PublishedProfileSummary::from(&sandbox),
            7,
            "sandbox-digest",
            "2026-01-04T05:06:07Z",
        ),
    ] {
        assert_eq!(summary.revision, revision);
        assert_eq!(summary.digest, digest);
        assert_eq!(summary.published_at, published_at);
    }
}

#[tokio::test]
async fn budget_write_admission_requires_the_rollout_gates() {
    use cma_platform::budget::RequestModelPolicy;
    use cma_types::CoreError;
    let store = Arc::new(FixtureStore(Mutex::new(StoredPlatformSettings {
        revision: 0,
        settings: PlatformSettings::default(),
        changes: PlatformSettingChanges::new(),
    })));
    let base = PlatformSettingsService::new(store.clone(), ActivityService::new(store.clone()));
    let who = Caller::new(
        SubjectId::new("operator-a"),
        Authorization::new([Capability::ConfigurePlatform]),
    );
    let mut settings = PlatformSettings::default();
    settings
        .model_budget
        .request_models
        .push(RequestModelPolicy {
            model: "model-a".into(),
            input_overhead_tokens: 22,
        });
    assert!(!base.model_request_budget_writes_enabled());
    assert!(!base.platform_spend_writes_enabled());
    let request_only = base.with_model_request_budget_writes_enabled(true);
    assert!(!request_only.model_request_budget_writes_enabled());
    assert!(!request_only.platform_spend_writes_enabled());
    let request_only = request_only.with_platform_spend_writes_enabled(true);
    assert!(!request_only.platform_spend_writes_enabled());
    assert_eq!(
        request_only.configure_platform(&who, 0, &settings).await,
        Err(CoreError::ModelBudgetWritesUnavailable)
    );
    assert_eq!(store.read().await.unwrap().revision, 0);
    let both = request_only.with_model_budget_writes_enabled(true);
    assert!(both.model_request_budget_writes_enabled());
    assert!(both.platform_spend_writes_enabled());
    assert_eq!(
        both.configure_platform(&who, 0, &settings)
            .await
            .unwrap()
            .revision,
        1
    );
}

#[test]
fn marketplace_publication_requires_contiguous_revisions() {
    use cma_platform::rules::{
        marketplace_publication_matches, marketplace_publication_scan_allowed,
        marketplace_revision_step, MarketplaceRevisionRefusal,
    };

    assert!(!marketplace_publication_scan_allowed(0));
    assert!(marketplace_publication_scan_allowed(1));
    assert_eq!(marketplace_revision_step(0, 1), Ok(1));
    assert_eq!(
        marketplace_revision_step(u32::MAX - 1, u32::MAX),
        Ok(u32::MAX)
    );
    assert_eq!(
        marketplace_revision_step(u32::MAX, 0),
        Err(MarketplaceRevisionRefusal::Overflow)
    );
    assert_eq!(
        marketplace_revision_step(1, 3),
        Err(MarketplaceRevisionRefusal::Discontinuity)
    );
    let start = Some("2026-01-02T03:04:05Z");
    let later = Some("2026-01-02T03:04:06Z");
    assert!(marketplace_publication_matches(2, 2, start, start));
    assert!(!marketplace_publication_matches(2, 1, start, start));
    assert!(!marketplace_publication_matches(2, 2, start, later));
    assert!(!marketplace_publication_matches(2, 2, start, None));
    assert!(marketplace_publication_matches(2, 2, None, None));
}

#[test]
fn marketplace_visibility_requires_scan_and_disables_private_sandbox_warmup() {
    use cma_platform::profiles::MarketplaceKind;
    use cma_platform::rules::{marketplace_visibility_plan, MarketplaceVisibilityPlan};
    use MarketplaceVisibilityPlan::{Refuse, ScanBeforeWrite, Write, WriteWithWarmupDisabled};

    for kind in [
        MarketplaceKind::Agent,
        MarketplaceKind::Workspace,
        MarketplaceKind::Sandbox,
    ] {
        for requested in ["public", "private"] {
            assert_eq!(marketplace_visibility_plan(true, kind, requested), Refuse);
        }
        assert_eq!(
            marketplace_visibility_plan(false, kind, "public"),
            ScanBeforeWrite
        );
    }
    assert_eq!(
        marketplace_visibility_plan(false, MarketplaceKind::Agent, "private"),
        Write
    );
    assert_eq!(
        marketplace_visibility_plan(false, MarketplaceKind::Workspace, "private"),
        Write
    );
    assert_eq!(
        marketplace_visibility_plan(false, MarketplaceKind::Sandbox, "private"),
        WriteWithWarmupDisabled
    );
}

#[test]
fn marketplace_publication_controls_the_public_row_and_author() {
    use cma_platform::rules::{
        marketplace_author_display, marketplace_public_row_visible,
        marketplace_publication_metadata_matches, marketplace_publication_timestamp_matches,
    };

    assert!(marketplace_public_row_visible(false, "public", false));
    assert!(!marketplace_public_row_visible(true, "public", false));
    assert!(!marketplace_public_row_visible(false, "private", false));
    assert!(!marketplace_public_row_visible(false, "public", true));

    let receipt = "2026-12-31T09:00:00Z";
    assert!(marketplace_publication_metadata_matches(0, None));
    assert!(!marketplace_publication_metadata_matches(0, Some(receipt)));
    assert!(marketplace_publication_metadata_matches(1, Some(receipt)));
    assert!(!marketplace_publication_metadata_matches(1, None));
    assert!(marketplace_publication_timestamp_matches(
        Some(receipt),
        receipt
    ));
    assert!(!marketplace_publication_timestamp_matches(None, receipt));
    assert!(!marketplace_publication_timestamp_matches(
        Some(receipt),
        "2026-12-31T09:00:01Z",
    ));

    assert_eq!(
        marketplace_author_display(Some("Author"), "system", "system"),
        "Author"
    );
    assert_eq!(marketplace_author_display(None, "system", "system"), "CMA");
    assert_eq!(
        marketplace_author_display(None, "owner", "system"),
        "Author unavailable"
    );
}

#[test]
fn marketplace_filters_keep_profile_and_owner_addresses() {
    use cma_platform::rules::{marketplace_owned_lookup_values, marketplace_public_lookup_values};
    assert_eq!(
        marketplace_public_lookup_values("agp_a"),
        ("agp_a", "public", true)
    );
    assert_eq!(
        marketplace_owned_lookup_values("agp_a", "owner"),
        ("agp_a", "owner")
    );
    assert_eq!(
        marketplace_owned_lookup_values("owner", "agp_a"),
        ("owner", "agp_a")
    );

    use cma_platform::profiles::lookup::{marketplace_owned_filter, marketplace_public_filter};
    use mongodb::bson::{doc, Bson};
    assert_eq!(
        marketplace_public_filter("agp_a"),
        doc! {"_id": "agp_a", "visibility": "public", "record.internal": {"$ne": true}, "retired_at": Bson::Null}
    );
    assert_eq!(
        marketplace_owned_filter("wkp_a", "owner"),
        doc! {"_id": "wkp_a", "owner": "owner"}
    );
}
