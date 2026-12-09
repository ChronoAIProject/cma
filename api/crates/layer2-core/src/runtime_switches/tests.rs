use std::{sync::Arc, time::Instant};

use cma_runtime_policy::{
    Revision, RuntimePolicyReader, RuntimeSwitchKey, Scope, SnapshotCell, SnapshotVersion,
    SwitchValues,
};
use uuid::Uuid;

use crate::{Authorization, Caller, Capability, SubjectId};

use super::{memory::MemorySwitchStore, *};

fn command() -> ChangeCommand {
    ChangeCommand {
        expected_epoch: Uuid::from_u128(1),
        expected_revision: Revision::ZERO,
        operation_id: Uuid::from_u128(2),
        set: [(RuntimeSwitchKey::SilentSignIn, true)]
            .into_iter()
            .collect(),
        reset_keys: vec![],
        reason_code: ReasonCode::Configure,
        issue_number: None,
    }
}

fn caller(capabilities: impl IntoIterator<Item = Capability>) -> Caller {
    Caller::new(SubjectId::new("operator"), Authorization::new(capabilities))
}

#[tokio::test]
async fn confirms_and_installs_once_then_replays_without_overwriting_newer_policy() {
    let store = Arc::new(MemorySwitchStore::seeded(StoredSwitches {
        version: SnapshotVersion::v1(Uuid::from_u128(1), Revision::ZERO),
        overrides: SwitchValues::default(),
    }));
    let cell = Arc::new(SnapshotCell::platform(Scope::AgentManager));
    let service = RuntimeSwitchService::new(store, cell.clone()).with_writes_enabled(true);
    let operator = caller([Capability::ConfigurePlatform]);
    let first = command();
    let receipt = service.change(&operator, first.clone()).await.unwrap();
    assert_eq!(
        cell.for_operation(Instant::now())
            .enabled(RuntimeSwitchKey::SilentSignIn),
        Some(true)
    );
    let mut second = first.clone();
    second.expected_revision = receipt.version.revision;
    second.operation_id = Uuid::from_u128(3);
    second.set = SwitchValues::default();
    second.reset_keys = vec![RuntimeSwitchKey::SilentSignIn];
    let newest = service.change(&operator, second).await.unwrap();
    assert_eq!(
        service.change(&operator, first.clone()).await.unwrap(),
        receipt
    );
    assert_eq!(
        cell.for_operation(Instant::now()).version(),
        Some(&newest.version)
    );
    assert_eq!(
        service.receipt(&operator, first.id()).await.unwrap(),
        Some(receipt)
    );
    let mut altered = first;
    altered.reason_code = ReasonCode::Rollback;
    assert_eq!(
        service.change(&operator, altered).await,
        Err(SwitchFailure::OperationConflict)
    );
    assert_eq!(
        service
            .history(&operator, newest.id.epoch, Revision::ZERO, 1)
            .await,
        Err(SwitchFailure::Forbidden)
    );
}

#[tokio::test]
async fn rejects_unauthorized_and_invalid_changes_before_touching_storage() {
    let store = Arc::new(MemorySwitchStore::default());
    let cell = Arc::new(SnapshotCell::platform(Scope::AgentManager));
    let disabled = RuntimeSwitchService::new(store.clone(), cell.clone());
    let service = RuntimeSwitchService::new(store.clone(), cell).with_writes_enabled(true);
    let operator = caller([Capability::ConfigurePlatform]);
    assert_eq!(
        disabled.change(&operator, command()).await,
        Err(SwitchFailure::WritesDisabled)
    );
    assert_eq!(
        service.change(&caller([]), command()).await,
        Err(SwitchFailure::Forbidden)
    );
    let mut invalid = command();
    invalid.reset_keys = vec![RuntimeSwitchKey::SilentSignIn];
    assert_eq!(
        service.change(&operator, invalid).await,
        Err(SwitchFailure::InvalidChange)
    );
    assert_eq!(store.read().await, Err(SwitchFailure::Uninitialized));
    assert_eq!(store.receipt(command().id()).await.unwrap(), None);
}

struct ReadStore(std::sync::Mutex<Result<StoredSwitches, SwitchFailure>>);

#[async_trait::async_trait]
impl RuntimeSwitchStore for ReadStore {
    async fn read(&self) -> Result<StoredSwitches, SwitchFailure> {
        self.0.lock().unwrap().clone()
    }
    async fn change(&self, _: AuthorizedChange) -> Result<ChangeResult, SwitchFailure> {
        Err(SwitchFailure::Unavailable)
    }
    async fn receipt(&self, _: ChangeId) -> Result<Option<ChangeReceipt>, SwitchFailure> {
        Err(SwitchFailure::Unavailable)
    }
    async fn history(
        &self,
        _: Uuid,
        _: Revision,
        _: u32,
    ) -> Result<Vec<ChangeReceipt>, SwitchFailure> {
        Err(SwitchFailure::Unavailable)
    }
}

#[tokio::test]
async fn authority_read_failure_preserves_values_and_marks_the_installed_generation_stale() {
    use cma_runtime_policy::Freshness;
    use std::time::Duration;

    let stored = StoredSwitches {
        version: SnapshotVersion::v1(Uuid::from_u128(1), Revision::new(1).unwrap()),
        overrides: SwitchValues::default(),
    };
    let operator = caller([Capability::ConfigurePlatform]);
    let mut malformed = stored.clone();
    malformed.version.registry_version += 1;
    for (failed, expected) in [
        (Err(SwitchFailure::Unavailable), SwitchFailure::Unavailable),
        (
            Err(SwitchFailure::Uninitialized),
            SwitchFailure::Uninitialized,
        ),
        (Ok(malformed), SwitchFailure::Malformed),
    ] {
        let store = Arc::new(ReadStore(std::sync::Mutex::new(failed)));
        let cell = Arc::new(SnapshotCell::platform(Scope::AgentManager));
        cell.install(
            stored.snapshot().unwrap(),
            Instant::now(),
            Duration::from_secs(1),
        )
        .unwrap();
        let service = RuntimeSwitchService::new(store.clone(), cell.clone());
        assert!(matches!(
            service.read(&caller([])).await,
            Err(SwitchFailure::Forbidden)
        ));
        assert_eq!(
            cell.for_operation(Instant::now()).freshness(),
            Freshness::Fresh
        );

        assert!(matches!(service.read(&operator).await, Err(ref error) if *error == expected));
        let captured = cell.for_operation(Instant::now());
        assert_eq!(captured.version(), Some(&stored.version));
        assert_eq!(
            captured.enabled(RuntimeSwitchKey::SandboxDetailTimings),
            Some(true)
        );
        assert!(captured.source_age().unwrap() >= Duration::from_secs(1));
        assert_eq!(captured.freshness(), Freshness::Stale);

        *store.0.lock().unwrap() = Ok(stored.clone());
        assert_eq!(
            service.read(&operator).await.unwrap().policy.freshness(),
            Freshness::Fresh
        );
    }
}

#[test]
fn retired_switch_cannot_be_set_or_reset_by_new_commands() {
    let mut set = command();
    set.set.insert(RuntimeSwitchKey::RetiredContextRetry, true);
    assert_eq!(set.validate(), Err(SwitchFailure::InvalidChange));
    let mut reset = command();
    reset.reset_keys.push(RuntimeSwitchKey::RetiredContextRetry);
    assert_eq!(reset.validate(), Err(SwitchFailure::InvalidChange));
}
