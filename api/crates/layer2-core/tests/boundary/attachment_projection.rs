use super::{accept_link, personal_context, ready_agent_store, NoOrganizations, NoUpload};
use layer2_core::{
    resource_access::{
        AccessError, AccessPurpose, ResourceAccessError, ResourceAccessService, ResourceCapability,
        ResourceSelector, ResourceTarget, ShareChange, ShareCommand, ShareMode,
    },
    sandbox::agent_attachments::{AgentAttachmentService, AttachmentError},
    Authorization, Capability,
};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    future::Future,
    sync::Arc,
    time::SystemTime,
};

const SELECTED_LINKS: usize = 37;

struct TestAllocator;

#[global_allocator]
static ALLOCATOR: TestAllocator = TestAllocator;

thread_local! {
    static MATCHING_ALLOCATIONS: Cell<Option<usize>> = const { Cell::new(None) };
}

// SAFETY: The allocator forwards all allocation and deallocation layouts to System.
unsafe impl GlobalAlloc for TestAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if layout == Layout::new::<[(&str, u64); SELECTED_LINKS]>() {
            let _ = MATCHING_ALLOCATIONS.try_with(|count| {
                if let Some(current) = count.get() {
                    count.set(Some(current.saturating_add(1)));
                }
            });
        }
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) };
    }
}

async fn count_matching_allocations<F: Future>(run: F) -> (usize, F::Output) {
    MATCHING_ALLOCATIONS.set(Some(0));
    let result = run.await;
    (MATCHING_ALLOCATIONS.replace(None).unwrap(), result)
}

#[tokio::test(flavor = "current_thread")]
async fn runtime_upload_does_not_allocate_a_selected_revision_buffer() {
    let (store, id) = ready_agent_store().await;
    let access = Arc::new(ResourceAccessService::new(store, Arc::new(NoOrganizations)));
    let service = AgentAttachmentService::with_writer(access.clone(), Arc::new(NoUpload));
    let owner = personal_context("owner");
    let mut recipient = personal_context("recipient");
    recipient.caller.authorization =
        Authorization::new([Capability::UseOwnSandboxes, Capability::ControlAnySandbox]);
    for index in 0..SELECTED_LINKS {
        accept_link(
            &access,
            &id,
            &recipient,
            ShareMode::View,
            &format!("{index:064x}"),
            &format!("projection-view-{index}"),
        )
        .await;
    }

    let capability = ResourceCapability::OperateAgent;
    let target = ResourceTarget::Agent {
        agent_id: id.clone(),
    };
    let authorize = || {
        access.authorize(
            &recipient,
            None,
            &target,
            capability,
            AccessPurpose::Mutation {
                started_at: SystemTime::now(),
            },
        )
    };

    // Count the same access operations on each path to account for allocations
    // in snapshot reading, policy evaluation and the successful read recheck.
    let (refusal_access, authorized) = count_matching_allocations(authorize()).await;
    let authorized = authorized.unwrap();
    assert_eq!(authorized.decision.share_revisions.len(), SELECTED_LINKS);
    assert!(authorized
        .snapshot
        .shares
        .iter()
        .all(|share| share.mode == ShareMode::View));
    let (refusal, result) =
        count_matching_allocations(service.authorize_runtime_upload(&recipient, None, &id)).await;
    assert!(matches!(
        result,
        Err(AttachmentError::Access(ResourceAccessError::Access(
            AccessError::Forbidden
        )))
    ));

    let first = authorized.snapshot.shares.first().unwrap();
    let write = access
        .change_share(
            &owner,
            None,
            ShareCommand {
                selector: ResourceSelector::Agent {
                    agent_id: id.clone(),
                },
                change: ShareChange::SetMode {
                    share_id: first.id.clone(),
                    mode: ShareMode::ViewWrite,
                },
                expected_share_revision: Some(first.revision),
                idempotency_key: "projection-upgrade-first".into(),
            },
        )
        .await
        .unwrap()
        .share;
    let (success_access, authorized) = count_matching_allocations(async {
        let authorized = authorize().await.unwrap();
        access
            .validate_read_result(&authorized, &target, capability)
            .await
            .unwrap();
        authorized
    })
    .await;
    assert_eq!(authorized.snapshot.shares.first(), Some(&write));
    assert_eq!(authorized.decision.share_revisions.len(), SELECTED_LINKS);
    assert_eq!(
        authorized.decision.share_revisions.first(),
        Some(&(write.id, write.revision))
    );
    let (success, result) =
        count_matching_allocations(service.authorize_runtime_upload(&recipient, None, &id)).await;
    result.unwrap();

    assert_eq!(
        [refusal, success],
        [refusal_access, success_access],
        "extra selected-revision buffer allocation in refusal or success"
    );
}
