use cma_sandbox_domain::lifecycle_blocker::SandboxLifecycleBlocker;
use cma_sandbox_domain::quota_usage::SandboxQuotaUsage;
use cma_sandbox_domain::runtime_binding::RuntimeBinding;
use cma_sandbox_domain::status::SandboxStatus;
use cma_sandbox_domain::store::{
    page, DesktopSessionRequest, Page, PageRequest, SandboxStoreError,
};
use cma_types::SandboxId;
use serde_json::json;

#[test]
fn desktop_request_preserves_the_authorized_runtime_binding() {
    let stored = json!({
        "runtime_id": "runtime-1",
        "runtime_version": "v1",
        "bound_at": "2026-01-01T00:00:00Z"
    });
    let legacy: RuntimeBinding = serde_json::from_value(stored.clone()).unwrap();
    assert_eq!(legacy.boot_id, None);
    assert_eq!(legacy.provision_generation, None);
    assert_eq!(serde_json::to_value(&legacy).unwrap(), stored);

    let request = DesktopSessionRequest {
        sandbox_id: SandboxId("sandbox-1".into()),
        session_id: "desktop-2".to_owned(),
        runtime: RuntimeBinding {
            boot_id: Some("boot-3".into()),
            provision_generation: Some(4),
            ..legacy
        },
    };
    let current = json!({
        "boot_id": "boot-3",
        "runtime_id": "runtime-1",
        "runtime_version": "v1",
        "provision_generation": 4,
        "bound_at": "2026-01-01T00:00:00Z"
    });
    assert_eq!(serde_json::to_value(&request.runtime).unwrap(), current);
    assert_eq!(
        serde_json::from_value::<RuntimeBinding>(current.clone()).unwrap(),
        request.runtime
    );
    let mut unknown = current;
    unknown["other"] = json!(true);
    assert!(serde_json::from_value::<RuntimeBinding>(unknown).is_err());
}

#[test]
fn sandbox_page_preserves_opaque_cursors_and_refuses_invalid_limits() {
    assert_eq!(
        PageRequest::default(),
        PageRequest {
            limit: 200,
            cursor: None
        }
    );
    let empty = PageRequest::new(200, Some(String::new())).unwrap();
    assert_eq!(empty.cursor.as_deref(), Some(""));
    for limit in [0, 201, u16::MAX] {
        assert_eq!(
            PageRequest::new(limit, None),
            Err(SandboxStoreError::InvalidPage)
        );
        let invalid = PageRequest {
            limit,
            cursor: None,
        };
        assert_eq!(
            page::<u8>(Vec::new(), &invalid),
            Err(SandboxStoreError::InvalidPage)
        );
    }
    let values = vec![
        ("d".into(), 4),
        ("a".into(), 1),
        ("c".into(), 3),
        ("b".into(), 2),
    ];
    let first = PageRequest::new(2, Some("a".into())).unwrap();
    assert_eq!(
        page(values.clone(), &first).unwrap(),
        Page {
            items: vec![2, 3],
            next: Some("c".into())
        }
    );
    let last = PageRequest::new(1, Some("c".into())).unwrap();
    assert_eq!(
        page(values, &last).unwrap(),
        Page {
            items: vec![4],
            next: None
        }
    );
}

#[test]
fn store_refusals_preserve_the_lifecycle_and_quota_evidence() {
    let busy = SandboxStoreError::LifecycleBusy {
        status: SandboxStatus::Active,
        reason: SandboxLifecycleBlocker::CheckpointInProgress,
    };
    assert_eq!(
        busy.to_string(),
        "sandbox lifecycle is busy: Active (CheckpointInProgress)"
    );
    let full = SandboxStoreError::LimitReached {
        limit: 4,
        live: 4,
        usage: SandboxQuotaUsage {
            active: 3,
            retiring_charged: 1,
            retiring_released: 2,
        },
    };
    assert_eq!(full.to_string(), "sandbox limit reached: 4 of 4");
    assert_eq!(
        SandboxStoreError::InvalidPage.to_string(),
        "invalid page request"
    );
}
