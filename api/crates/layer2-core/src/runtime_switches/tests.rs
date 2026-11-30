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
