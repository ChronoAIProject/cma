use cma_core_store::snapshot_hierarchy::{rules::*, *};
use layer2_core::sandbox::store::{PageRequest, SandboxStoreError, MAX_PAGE_SIZE};
use layer2_core::{SandboxId, WorkspaceId};

#[test]
fn hierarchy_rules_open_repeat_and_complete_a_snapshot() {
    for target in [HierarchyTarget::Sandbox, HierarchyTarget::Detail] {
        assert!(snapshot_session_is_used(true, target));
        assert!(!snapshot_session_is_used(false, target));
    }
    assert!(!snapshot_session_is_used(true, HierarchyTarget::Workspace));

    assert!(attempt_is_repeated(AttemptFailure::Driver {
        transient: true
    }));
    assert!(!attempt_is_repeated(AttemptFailure::Driver {
        transient: false
    }));
    assert!(!attempt_is_repeated(AttemptFailure::Refused));

    for (requested, read) in [
        (0, BatchRead::Empty),
        (1, BatchRead::Read),
        (200, BatchRead::Read),
        (201, BatchRead::Invalid),
    ] {
        assert_eq!(batch_read(requested, 200), read);
    }

    assert!(active_start_is_missing(Some(0), None));
    assert!(!active_start_is_missing(
        Some(0),
        Some("2026-11-14T00:00:00Z")
    ));
    assert!(!active_start_is_missing(None, None));
}

#[test]
fn hierarchy_reads_keep_their_session_bounds_and_errors() {
    let (sandbox, workspace) = (SandboxId("sbx_a".into()), WorkspaceId("wks_a".into()));
    assert!(Target::Sandbox(&sandbox).uses_snapshot_session(true));
    assert!(Target::Detail(&sandbox).uses_snapshot_session(true));
    assert!(!Target::Detail(&sandbox).uses_snapshot_session(false));
    assert!(!Target::Workspace(&workspace).uses_snapshot_session(true));

    let maximum = usize::from(MAX_PAGE_SIZE);
    assert_eq!(batch_needs_read(&[]), Ok(false));
    assert_eq!(batch_needs_read(&vec![sandbox.clone(); maximum]), Ok(true));
    assert_eq!(
        batch_needs_read(&vec![sandbox; maximum + 1]),
        Err(SandboxStoreError::InvalidPage)
    );
    let page = |limit| PageRequest {
        cursor: None,
        limit,
    };
    assert_eq!(check_owner_page(&page(MAX_PAGE_SIZE)), Ok(()));
    for limit in [0, MAX_PAGE_SIZE + 1] {
        assert_eq!(
            check_owner_page(&page(limit)),
            Err(SandboxStoreError::InvalidPage)
        );
    }

    assert_eq!(settle_attempt(Ok(7)), Some(Ok(7)));
    assert_eq!(
        settle_attempt::<()>(Err(SandboxStoreError::NotFound.into())),
        Some(Err(SandboxStoreError::NotFound))
    );
    let lasting = mongodb::error::Error::custom("lasting");
    let message = lasting.to_string();
    assert_eq!(
        settle_attempt::<()>(Err(lasting.into())),
        Some(Err(SandboxStoreError::Unavailable(message)))
    );
}
