use cma_sandbox_domain::failed_provision_record::{
    failed_provision_preserved, SandboxFailedRuntimeProvision,
};
use cma_sandbox_domain::home_recovery_records::{SandboxHomeRecovery, SandboxRecoveryPause};
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
use cma_sandbox_domain::runtime_binding::RuntimeBinding;
use cma_sandbox_domain::runtime_reservation::SandboxRuntimeProvisionReservation;
use cma_types::SubjectId;

#[test]
fn failed_provision_requires_the_exact_held_evidence() {
    let original = SandboxFailedRuntimeProvision {
        owner: SubjectId("owner".into()),
        reservation: SandboxRuntimeProvisionReservation {
            operation_id: "image-change".into(),
            generation: 3,
        },
        operation: ActiveOpLease::successor(
            None,
            "image-change".into(),
            MajorOpKind::UpdateSandboxImage,
            "member".into(),
            1,
        )
        .unwrap(),
        source: RuntimeBinding {
            runtime_id: "runtime".into(),
            boot_id: Some("boot".into()),
            runtime_version: "image".into(),
            provision_generation: Some(2),
            bound_at: "binding-time".into(),
        },
        home: SandboxHomeRecovery {
            home_identity: "home".into(),
            source_generation: 2,
            resume_pause: Some(SandboxRecoveryPause {
                notice: Some("notice".into()),
            }),
        },
    };
    assert!(failed_provision_preserved(None, None));
    assert!(failed_provision_preserved(
        Some(&original),
        Some(&original.clone())
    ));
    assert!(!failed_provision_preserved(Some(&original), None));
    assert!(!failed_provision_preserved(None, Some(&original)));
    let edits: [fn(&mut SandboxFailedRuntimeProvision); 10] = [
        |row| row.owner = SubjectId("other".into()),
        |row| row.reservation.operation_id.push_str("-other"),
        |row| row.reservation.generation += 1,
        |row| row.operation.lease_until_ms += 1,
        |row| row.operation.op_fence += 1,
        |row| row.source.boot_id = None,
        |row| row.source.bound_at.push_str("-other"),
        |row| row.home.home_identity.push_str("-other"),
        |row| row.home.source_generation += 1,
        |row| row.home.resume_pause.as_mut().unwrap().notice = None,
    ];
    for edit in edits {
        let mut candidate = original.clone();
        edit(&mut candidate);
        assert_ne!(original, candidate);
        assert!(!failed_provision_preserved(
            Some(&original),
            Some(&candidate)
        ));
    }
}
