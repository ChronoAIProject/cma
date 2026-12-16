use std::sync::Arc;

use super::*;
use crate::{
    platform_service::{SandboxQuotaOverride, SandboxQuotaStore},
    profiles::InMemoryProfileStore,
    sandbox::{FixedSandboxCredentialPrerequisite, SandboxPolicy, SandboxService},
    Authorization, Caller, Capability, StoreError,
};

fn candidate(index: usize, default_limit: u16) -> SandboxAdmission {
    let mut sandbox = super::launch_command_tests::fresh_launch_sandbox(
        &index.to_string(),
        &format!("quota-launch-{index}"),
    );
    sandbox.owner = SubjectId::new("quota-owner");
    sandbox.profile.digest = crate::profiles::content_digest(&sandbox.profile.content).unwrap();
    let at = sandbox.created_at.clone();
    let name = SandboxAdmissionName::Exact(sandbox.name.clone());
    SandboxAdmission::new(sandbox, name, default_limit, at).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sandbox_quotas_serialize_concurrent_creation_and_preserve_existing_sandboxes() {
    let store = Arc::new(InMemorySandboxStore::default());
    let owner = SubjectId::new("quota-owner");
    let caller = Caller::new(
        owner.clone(),
        Authorization::new([Capability::UseOwnSandboxes]),
    );
    let service = SandboxService::new(
        store.clone(),
        Arc::new(InMemoryProfileStore::default()),
        SandboxPolicy {
            max_sandboxes_per_owner: 1,
            ..SandboxPolicy::default()
        },
        Arc::new(FixedSandboxCredentialPrerequisite::Ready),
    );
    store.change_quota(&owner, 0, Some(2)).await.unwrap();
    let mut tasks = Vec::new();
    for index in 0..12 {
        let store = store.clone();
        tasks.push(tokio::spawn(async move {
            let request = candidate(index, 1);
            let result = store.admit_sandbox(request.clone()).await;
            (request, result)
        }));
    }
    let mut admitted = Vec::new();
    for task in tasks {
        let (request, result) = task.await.unwrap();
        match result {
            Ok(SandboxAdmissionResult::Created(sandbox)) => admitted.push((request, sandbox)),
            Err(SandboxStoreError::LimitReached {
                limit: 2, live: 2, ..
            }) => {}
            result => panic!("unexpected admission {result:?}"),
        }
    }
    assert_eq!(admitted.len(), 2);
    let capacity = service.capacity(&caller).await.unwrap();
    assert_eq!(
        (capacity.limit, capacity.live, capacity.available),
        (2, 2, 0)
    );
    store.change_quota(&owner, 1, Some(0)).await.unwrap();
    let capacity = service.capacity(&caller).await.unwrap();
    assert_eq!(
        (capacity.limit, capacity.live, capacity.available),
        (0, 2, 0)
    );
    for (request, sandbox) in admitted {
        assert_eq!(
            store.admit_sandbox(request).await.unwrap(),
            SandboxAdmissionResult::Existing(sandbox)
        );
    }
    assert!(matches!(
        store.admit_sandbox(candidate(20, 1)).await,
        Err(SandboxStoreError::LimitReached {
            limit: 0,
            live: 2,
            ..
        })
    ));
    store.change_quota(&owner, 2, None).await.unwrap();
    let capacity = service.capacity(&caller).await.unwrap();
    assert_eq!(
        (capacity.limit, capacity.live, capacity.available),
        (1, 2, 0)
    );
    assert_eq!(
        store.change_quota(&owner, 0, Some(3)).await,
        Err(StoreError::RevisionConflict {
            expected: 0,
            actual: 3
        })
    );
}

#[tokio::test]
async fn sandbox_quotas_never_change_visitor_limits_or_public_registration_caps() {
    let store = InMemorySandboxStore::default();
    let owner = SubjectId::new("quota-owner");
    store.change_quota(&owner, 0, Some(0)).await.unwrap();
    let mut first = candidate(1, 1);
    first.limit_class = SandboxLimitClass::Visitor;
    assert!(matches!(
        store.admit_sandbox(first).await,
        Ok(SandboxAdmissionResult::Created(_))
    ));
    store.change_quota(&owner, 1, Some(u16::MAX)).await.unwrap();
    let mut second = candidate(2, 1);
    second.limit_class = SandboxLimitClass::Visitor;
    assert!(matches!(
        store.admit_sandbox(second).await,
        Err(SandboxStoreError::LimitReached {
            limit: 1,
            live: 1,
            ..
        })
    ));
    let (quota, _) = store.read_quota(&owner).await.unwrap();
    assert_eq!(quota.effective_limit(10, Some(2)), 2);
    assert_eq!(quota.effective_limit(0, None), u16::MAX);
    assert_eq!(
        SandboxQuotaOverride::default().effective_limit(1, Some(2)),
        1
    );
    assert_eq!(
        SandboxQuotaOverride {
            revision: 3,
            limit: Some(0)
        }
        .effective_limit(10, Some(2)),
        0
    );
}
