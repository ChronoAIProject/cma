use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_ops::scoped_sandbox_dispatch_rules::{
    ScopedSandboxRoute, image_update_sandbox, original_quiescence_required, scoped_sandbox_route,
    supports_numbered_sandbox,
};

#[test]
fn numbered_dispatch_preserves_prepared_and_cold_separation() {
    use MajorOpKind::*;
    use ScopedSandboxRoute::*;
    for (kind, expected) in [
        (ProvisionSandbox, ColdCreate),
        (ClaimPreparedSandbox, PreparedCreate),
        (PauseSandbox, Pause),
        (ReviveSandbox, Revive),
        (UpdateSandboxImage, ImageUpdate),
        (RetireSandbox, Unsupported),
        (CreateWorkspace, Unsupported),
        (RemoveWorkspace, Unsupported),
        (StartAgent, Unsupported),
        (Turn, Unsupported),
        (StopAgent, Unsupported),
        (RestartAgent, Unsupported),
        (DeleteAgent, Unsupported),
    ] {
        assert_eq!(scoped_sandbox_route(kind), expected);
        assert_eq!(supports_numbered_sandbox(kind), expected != Unsupported);
    }
}

#[test]
fn only_recovery_without_receipt_requires_original_quiescence() {
    assert!(!original_quiescence_required::<()>(None));
    assert!(original_quiescence_required::<()>(Some(None)));
    assert!(!original_quiescence_required(Some(Some(&()))));
}

#[test]
fn publication_carries_only_the_exact_typed_receipt() {
    use MajorOpKind::*;
    use cma_sandbox_ops::scoped_sandbox_dispatch_rules::{
        ScopedSandboxReceipt::*, scoped_publication_receipt,
    };

    for kind in [
        ProvisionSandbox,
        ClaimPreparedSandbox,
        PauseSandbox,
        ReviveSandbox,
        UpdateSandboxImage,
        RetireSandbox,
    ] {
        for receipt in [
            ColdCreate(1),
            PreparedCreate(2),
            Pause(3),
            Revive(4),
            ImageUpdate(5),
        ] {
            let expected = match (&receipt, kind) {
                (ColdCreate(1), ProvisionSandbox) => Some(ColdCreate(1)),
                (PreparedCreate(2), ClaimPreparedSandbox) => Some(PreparedCreate(2)),
                (Pause(3), PauseSandbox) => Some(Pause(3)),
                (Revive(4), ReviveSandbox) => Some(Revive(4)),
                (ImageUpdate(5), UpdateSandboxImage) => Some(ImageUpdate(5)),
                _ => None,
            };
            assert_eq!(scoped_publication_receipt(kind, receipt), expected);
        }
    }
}

#[test]
fn rollback_carries_only_the_exact_typed_receipt() {
    use MajorOpKind::*;
    use cma_sandbox_ops::scoped_sandbox_dispatch_rules::{
        ScopedRollbackReceipt::*, scoped_rollback_receipt,
    };

    for kind in [
        ProvisionSandbox,
        ClaimPreparedSandbox,
        PauseSandbox,
        ReviveSandbox,
        UpdateSandboxImage,
        RetireSandbox,
    ] {
        for receipt in [Create(3), Pause, Revive(5), ImageUpdate(7)] {
            let expected = match (&receipt, kind) {
                (Create(3), ProvisionSandbox | ClaimPreparedSandbox) => Some(Create(3)),
                (Pause, PauseSandbox) => Some(Pause),
                (Revive(5), ReviveSandbox) => Some(Revive(5)),
                (ImageUpdate(7), UpdateSandboxImage) => Some(ImageUpdate(7)),
                _ => None,
            };
            assert_eq!(scoped_rollback_receipt(kind, receipt), expected);
        }
    }
}

#[test]
fn publication_clock_and_trace_rules_preserve_their_exact_limits() {
    use cma_operation_runner::fenced_timeout::Confirmed;
    use cma_sandbox_ops::scoped_sandbox_dispatch_rules::{
        publication_is_applied, publication_signed_millis,
    };
    assert!(publication_is_applied(Some(Confirmed::Applied(()))));
    for observed in [
        None,
        Some(Confirmed::Replayed(())),
        Some(Confirmed::StaleFence),
        Some(Confirmed::Superseded),
    ] {
        assert!(!publication_is_applied(observed));
    }
    assert_eq!(publication_signed_millis(Some(0)), Some(0));
    assert_eq!(
        publication_signed_millis(Some(i64::MAX as u128)),
        Some(i64::MAX)
    );
    assert_eq!(publication_signed_millis(Some(i64::MAX as u128 + 1)), None);
    assert_eq!(publication_signed_millis(None), None);
}

#[test]
fn image_update_read_preserves_the_original_sandbox() {
    assert_eq!(
        image_update_sandbox::<_, _, &str>(Ok(Some(("sandbox", "target")))),
        Some("sandbox")
    );
    assert_eq!(image_update_sandbox::<&str, &str, &str>(Ok(None)), None);
    assert_eq!(
        image_update_sandbox::<&str, &str, _>(Err("read failed")),
        None
    );
}

#[tokio::test]
async fn numbered_dispatch_polls_only_the_admitted_provider() {
    use cma_sandbox_ops::scoped_sandbox_effects::{
        fence_numbered_sandbox, stopped_numbered_source,
    };

    let create = fence_numbered_sandbox(
        MajorOpKind::ClaimPreparedSandbox,
        async { panic!("prepared create must not check image finality") },
        async { Ok::<_, ()>(Some("prepared")) },
        async { panic!("prepared create must not check cold Create finality") },
        |_| async { panic!("prepared create must not read retained Sandbox state") },
    )
    .await;
    assert_eq!(create, Ok(Some("prepared")));
    let other = fence_numbered_sandbox(
        MajorOpKind::RetireSandbox,
        async { panic!("retirement dispatch does not check image finality") },
        async { panic!("retirement dispatch does not check prepared Create finality") },
        async { panic!("retirement dispatch does not check cold Create finality") },
        |route| async move {
            assert_eq!(route, ScopedSandboxRoute::Unsupported);
            Ok::<Option<&str>, ()>(None)
        },
    )
    .await;
    assert_eq!(other, Ok(None));
    let stopped = stopped_numbered_source(
        MajorOpKind::ReviveSandbox,
        async { Ok::<_, ()>(Some("original")) },
        async { panic!("Revive reads its own predecessor") },
    )
    .await;
    assert_eq!(stopped, Ok(Some("original")));
    let stopped = stopped_numbered_source(
        MajorOpKind::UpdateSandboxImage,
        async { panic!("Image update does not read a Revive predecessor") },
        async { Ok::<_, ()>(Some("stopped target")) },
    )
    .await;
    assert_eq!(stopped, Ok(Some("stopped target")));
    let stopped = stopped_numbered_source(
        MajorOpKind::PauseSandbox,
        async { panic!("Pause does not read a Revive predecessor") },
        async { panic!("Pause does not read an image-update predecessor") },
    )
    .await;
    assert_eq!(stopped, Ok::<Option<&str>, ()>(None));
}

#[tokio::test]
async fn numbered_image_update_quiesces_before_execution() {
    use cma_operation_runner::fenced_timeout::PhaseBError;
    use cma_sandbox_ops::scoped_sandbox_effects::execute_numbered_image_update;
    use layer2_core::sandbox::{
        SandboxRotationIdentity, SandboxStoreError, SandboxUnpublishedRecoveryProof,
        SandboxUnpublishedRecoveryQuiescence, SandboxUnpublishedRecoveryState,
    };
    use std::cell::RefCell;

    let calls = RefCell::new(Vec::new());
    for (recovery, confirmed, expected) in [
        (false, false, &["read", "execute"][..]),
        (true, true, &["read", "execute"][..]),
        (true, false, &["read", "quiesce", "execute"][..]),
    ] {
        let (mut sandbox, status) = super::runtime_authority_fixture();
        let id = sandbox.id.clone();
        let expected_id = &id;
        if recovery {
            sandbox.lifecycle.unpublished_recovery =
                Some(Box::new(SandboxUnpublishedRecoveryState {
                    operation_id: "update".into(),
                    admitted_at: "2026-09-05T00:00:00Z".into(),
                    identity: SandboxRotationIdentity::capture(&sandbox, &[]).unwrap(),
                    reserved_predecessor: None,
                    proof: Box::new(SandboxUnpublishedRecoveryProof {
                        sandbox_id: id.clone(),
                        runtime_id: "runtime-old".into(),
                        runtime_generation: 1,
                        reserved_provision: None,
                        observed_provision_generation: None,
                        home_identity: status.home_identity.clone(),
                        boot_id: Some(status.boot_id.clone()),
                        runtime_process_absent: false,
                        requires_native_quiescence: true,
                        provider_plan_sha256: "digest".into(),
                        provider_plan: serde_json::json!({}),
                        conversations: vec![],
                    }),
                    quiescence: confirmed.then(|| SandboxUnpublishedRecoveryQuiescence {
                        operation_id: "update".into(),
                        runtime_id: "runtime-old".into(),
                        runtime_generation: 1,
                        home_identity: status.home_identity.clone(),
                        boot_id: Some(status.boot_id.clone()),
                        provider_plan_sha256: "digest".into(),
                        runtime_process_absent: true,
                        conversations: vec![],
                        completed_at: "2026-09-05T00:00:00Z".into(),
                    }),
                }));
        }
        let result = execute_numbered_image_update(
            async {
                calls.borrow_mut().push("read");
                Ok(Some((sandbox, ())))
            },
            |sandbox| {
                assert_eq!(&sandbox.id, expected_id);
                calls.borrow_mut().push("quiesce");
                std::future::ready(Ok(()))
            },
            async {
                calls.borrow_mut().push("execute");
                Ok("original target")
            },
        )
        .await;
        assert_eq!(result, Ok("original target"));
        assert_eq!(calls.take(), expected);
    }
    let result = execute_numbered_image_update(
        async {
            Err::<Option<(layer2_core::sandbox::Sandbox, ())>, _>(SandboxStoreError::Conflict)
        },
        |_| async { panic!("failed target read cannot quiesce") },
        async { panic!("failed target read cannot execute") },
    )
    .await;
    assert_eq!(result, Err::<(), _>(PhaseBError::CustodyLost));
    let result = execute_numbered_image_update(
        async { Ok(None::<(layer2_core::sandbox::Sandbox, ())>) },
        |_| async { panic!("a missing target cannot quiesce") },
        async { panic!("a missing target cannot execute") },
    )
    .await;
    assert_eq!(result, Err::<(), _>(PhaseBError::CustodyLost));
}

#[tokio::test]
async fn numbered_publication_traces_only_applied() {
    use cma_operation_runner::fenced_timeout::{
        Confirmed, OperationContext, OperationResource, QuiescenceTarget,
    };
    use cma_sandbox_ops::{
        scoped_sandbox_dispatch_rules::{ScopedRollbackReceipt, ScopedSandboxReceipt},
        scoped_sandbox_effects::{
            publication_time_ms, publish_numbered_rollback, publish_numbered_sandbox,
        },
    };
    use layer2_core::sandbox::SandboxStoreError;
    use std::{
        io::{self, Write},
        sync::{Arc, Mutex},
        time::{Duration, SystemTime},
    };
    struct Capture(Arc<Mutex<Vec<u8>>>);
    impl Write for Capture {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    let lease = serde_json::from_value(serde_json::json!({
        "op_id": "resume", "op_kind": "revive_sandbox", "op_fence": 7, "owner_member": "member",
        "lease_until_ms": 100, "deadline_at_ms": 200, "phase": "executing",
    }))
    .unwrap();
    let (sandbox, _) = super::runtime_authority_fixture();
    let ctx = OperationContext {
        sandbox_id: sandbox.id,
        resource: OperationResource::Sandbox,
        lease,
        owner_epoch: 2,
        runtime_generation: 7,
        attempt: 0,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: "id".into(),
            claim: None,
            controller: None,
        },
    };
    let trace = Arc::new(Mutex::new(Vec::new()));
    let writer = trace.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_max_level(tracing::Level::DEBUG)
        .with_writer(move || Capture(writer.clone()))
        .finish();
    let _subscriber = tracing::subscriber::set_default(subscriber);
    for confirmation in [
        Confirmed::Applied(()),
        Confirmed::Replayed(()),
        Confirmed::StaleFence,
        Confirmed::Superseded,
    ] {
        trace.lock().unwrap().clear();
        let observed = publish_numbered_sandbox(
            &ctx,
            ScopedSandboxReceipt::<(), (), (), u8, ()>::Revive(31),
            |receipt, wall, text| {
                assert_eq!(receipt, ScopedSandboxReceipt::Revive(31));
                assert_eq!(text, layer2_core::rfc3339_at(wall));
                std::future::ready(Ok(confirmation))
            },
        )
        .await
        .unwrap();
        assert_eq!(observed, confirmation);
        let emitted = String::from_utf8(trace.lock().unwrap().clone()).unwrap();
        assert_eq!(
            emitted.contains("terminal_applied"),
            confirmation == Confirmed::Applied(())
        );
    }
    let refused = publish_numbered_sandbox(
        &ctx,
        ScopedSandboxReceipt::<(), (), (), u8, ()>::Pause(()),
        |_, _, _| async { panic!("mismatched Phase C must not publish") },
    )
    .await;
    assert!(matches!(
        refused,
        Err(SandboxStoreError::InvalidTransaction(
            "receipt does not match the admitted Sandbox operation"
        ))
    ));
    let refused = publish_numbered_rollback(
        MajorOpKind::ReviveSandbox,
        ScopedRollbackReceipt::<(), u8, ()>::Pause,
        |_, _| async { panic!("mismatched Phase R must not publish") },
    )
    .await;
    assert!(matches!(
        refused,
        Err(SandboxStoreError::InvalidTransaction(
            "rollback receipt does not match the admitted Sandbox operation"
        ))
    ));
    let accepted = publish_numbered_rollback(
        MajorOpKind::ReviveSandbox,
        ScopedRollbackReceipt::<(), u8, ()>::Revive(53),
        |receipt, _| {
            assert_eq!(receipt, ScopedRollbackReceipt::Revive(53));
            std::future::ready(Ok(Confirmed::Replayed(())))
        },
    )
    .await;
    assert_eq!(accepted.unwrap(), Confirmed::Replayed(()));
    assert_eq!(publication_time_ms(SystemTime::UNIX_EPOCH).unwrap(), 0);
    assert!(matches!(
        publication_time_ms(SystemTime::UNIX_EPOCH - Duration::from_millis(1)),
        Err(SandboxStoreError::InvalidTransaction(
            "invalid publication time"
        ))
    ));
}
