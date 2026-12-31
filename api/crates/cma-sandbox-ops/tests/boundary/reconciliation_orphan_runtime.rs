use std::sync::Mutex;

use cma_sandbox_ops::sandbox::{
    reconciliation_orphan_rules::{
        orphan_handle_matches, retain_orphan_runtime, OrphanBinding, OrphanRuntimeAuthority,
    },
    reconciliation_orphan_runtime::{reconcile_orphan_runtime, OrphanRuntimeStore},
};
use layer2_core::{
    sandbox::{store::ReconciliationSandbox, SandboxStatus, SandboxStoreError},
    SandboxId,
};
use layer3_adapter::{RuntimeHandle, RuntimeLifecycle, RuntimeObservation};

#[test]
fn retained_runtime_edges_match_durable_authority() {
    let settled = || OrphanRuntimeAuthority {
        status: SandboxStatus::Paused,
        current: None,
        suspended_handle: None,
        high_water: 7,
        has_provision: false,
        has_live_operation: false,
        has_checkpoint: false,
        home_released: Some(false),
    };
    assert!(orphan_handle_matches(b"runtime-1", b"runtime-1"));
    assert!(!orphan_handle_matches(b"runtime-12", b"runtime-1"));
    assert!(!orphan_handle_matches(b"runtime-1", b"runtime-2"));

    let keep = |authority, handle: &[u8], generation| {
        retain_orphan_runtime(&authority, handle, generation)
    };
    assert!(!keep(settled(), b"remote:old", 7));
    assert!(keep(settled(), b"remote:future", 8));
    assert!(keep(settled(), b"agent-sandbox:old", 6));
    assert!(!keep(settled(), b"agent-sandboxes:old", 6));
    assert!(!keep(
        OrphanRuntimeAuthority {
            home_released: Some(true),
            ..settled()
        },
        b"agent-sandbox:old",
        6,
    ));
    assert!(!keep(
        OrphanRuntimeAuthority {
            home_released: None,
            ..settled()
        },
        b"agent-sandbox:old",
        6,
    ));
    for authority in [
        OrphanRuntimeAuthority {
            status: SandboxStatus::Active,
            ..settled()
        },
        OrphanRuntimeAuthority {
            has_provision: true,
            ..settled()
        },
        OrphanRuntimeAuthority {
            has_live_operation: true,
            ..settled()
        },
        OrphanRuntimeAuthority {
            has_checkpoint: true,
            ..settled()
        },
    ] {
        assert!(keep(authority, b"remote:old", 7));
    }
    for status in [SandboxStatus::Retiring, SandboxStatus::Retired] {
        assert!(!keep(
            OrphanRuntimeAuthority {
                status,
                ..settled()
            },
            b"remote:old",
            7
        ));
    }
    for authority in [
        OrphanRuntimeAuthority {
            current: Some(OrphanBinding {
                handle: b"remote:old",
                generation: Some(6),
            }),
            ..settled()
        },
        OrphanRuntimeAuthority {
            current: Some(OrphanBinding {
                handle: b"remote:other",
                generation: None,
            }),
            ..settled()
        },
        OrphanRuntimeAuthority {
            suspended_handle: Some(b"remote:old"),
            ..settled()
        },
    ] {
        assert!(keep(authority, b"remote:old", 6));
    }
    assert!(!keep(
        OrphanRuntimeAuthority {
            current: Some(OrphanBinding {
                handle: b"remote:other",
                generation: Some(7)
            }),
            ..settled()
        },
        b"remote:old",
        6,
    ));
    assert!(!keep(
        OrphanRuntimeAuthority {
            suspended_handle: Some(b"remote:older"),
            ..settled()
        },
        b"remote:old",
        6,
    ));
}

struct Port {
    pool: bool,
    row: Mutex<Option<ReconciliationSandbox>>,
    claim: bool,
    seen: Mutex<Vec<&'static str>>,
}

#[async_trait::async_trait]
impl OrphanRuntimeStore for Port {
    async fn unowned_runtime_authority(
        &self,
        id: &SandboxId,
        generation: u64,
        handle: &str,
    ) -> Result<bool, SandboxStoreError> {
        self.seen.lock().unwrap().push("pool");
        assert_eq!(id.as_str(), "sbx_authority");
        assert_eq!(generation, 1);
        assert_eq!(handle, "runtime-old");
        Ok(self.pool)
    }

    async fn reconciliation_sandbox(
        &self,
        id: &SandboxId,
    ) -> Result<ReconciliationSandbox, SandboxStoreError> {
        self.seen.lock().unwrap().push("sandbox");
        assert_eq!(id.as_str(), "sbx_authority");
        Ok(self.row.lock().unwrap().take().expect("one read"))
    }

    async fn check_orphan_claim(&self) -> Result<(), SandboxStoreError> {
        self.seen.lock().unwrap().push("claim");
        if self.claim {
            Ok(())
        } else {
            Err(SandboxStoreError::Conflict)
        }
    }

    async fn reclaim_runtime(
        &self,
        observed: &RuntimeObservation,
    ) -> Result<(), SandboxStoreError> {
        self.seen.lock().unwrap().push("reclaim");
        let expected = observation();
        assert_eq!(observed.sandbox_id, expected.sandbox_id);
        assert_eq!(observed.handle, expected.handle);
        assert_eq!(observed.generation, expected.generation);
        assert_eq!(observed.image_sha256, expected.image_sha256);
        assert_eq!(observed.spec_fingerprint, expected.spec_fingerprint);
        assert_eq!(observed.runtime_contract, expected.runtime_contract);
        assert_eq!(observed.lifecycle.state, expected.lifecycle.state);
        assert_eq!(observed.lifecycle.reason, expected.lifecycle.reason);
        Ok(())
    }
}

fn observation() -> RuntimeObservation {
    RuntimeObservation {
        sandbox_id: "sbx_authority".into(),
        generation: 1,
        handle: RuntimeHandle::new("runtime-old"),
        image_sha256: "original-image".into(),
        spec_fingerprint: "original-spec".into(),
        runtime_contract: "original-contract".into(),
        lifecycle: RuntimeLifecycle {
            state: "Running".into(),
            reason: None,
        },
    }
}

#[tokio::test]
async fn pool_and_claim_checks_fence_reclaim() {
    let (owned, _) = super::runtime_authority_fixture();
    owned.validate().unwrap();
    let mut corrupt_row = owned.clone();
    corrupt_row.id = SandboxId("sandbox-orphan".into());
    let cases = [
        (true, ReconciliationSandbox::Missing, false, vec!["pool"]),
        (
            false,
            ReconciliationSandbox::Quarantined,
            false,
            vec!["pool", "sandbox"],
        ),
        (
            false,
            ReconciliationSandbox::Present(Box::new(owned)),
            false,
            vec!["pool", "sandbox"],
        ),
        (
            false,
            ReconciliationSandbox::Present(Box::new(corrupt_row)),
            false,
            vec!["pool", "sandbox"],
        ),
        (
            false,
            ReconciliationSandbox::Missing,
            false,
            vec!["pool", "sandbox", "claim"],
        ),
        (
            false,
            ReconciliationSandbox::Missing,
            true,
            vec!["pool", "sandbox", "claim", "reclaim"],
        ),
    ];
    for (pool, row, claim, seen) in cases {
        let corrupt = matches!(&row, ReconciliationSandbox::Present(row) if row.id.as_str() != "sbx_authority");
        let fenced = !pool && matches!(row, ReconciliationSandbox::Missing) && !claim;
        let port = Port {
            pool,
            row: Mutex::new(Some(row)),
            claim,
            seen: Mutex::new(vec![]),
        };
        let result = reconcile_orphan_runtime(&port, &observation()).await;
        if corrupt {
            assert!(matches!(result, Err(SandboxStoreError::Corrupt(_))));
        } else if fenced {
            assert!(matches!(result, Err(SandboxStoreError::Conflict)));
        } else {
            result.unwrap();
        }
        assert_eq!(*port.seen.lock().unwrap(), seen);
    }
}
