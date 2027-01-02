use cma_operation_runner::fenced_timeout::create_home_save_rules::{
    cold_progress_postimage_allowed, create_home_save, HomeEvidenceAction, HomeEvidenceSave,
    HomeProgressResult,
};
use cma_sandbox_domain::{
    lease::OpExecPhase, runtime_binding::RuntimeBinding, status::SandboxStatus,
};

#[test]
fn cold_progress_accepts_the_original_generation_and_revision() {
    let binding = |generation, boot_id| RuntimeBinding {
        boot_id,
        runtime_id: "fixture".into(),
        runtime_version: "v1".into(),
        provision_generation: Some(generation),
        bound_at: "original".into(),
    };
    let allowed = |revision, next_revision, runtime| {
        cold_progress_postimage_allowed(
            "sandbox",
            OpExecPhase::Executing,
            revision,
            3,
            "sandbox",
            SandboxStatus::Provisioning,
            next_revision,
            runtime,
        )
    };
    let historical = binding(3, None);
    let wrong_generation = binding(2, None);
    let malformed_boot = binding(3, Some("ABCDE".into()));
    let exact = binding(3, Some("a".repeat(32)));
    assert!(allowed(9, 10, None));
    assert!(allowed(9, 10, Some(&historical)));
    assert!(allowed(9, 10, Some(&exact)));
    assert!(!allowed(9, 10, Some(&wrong_generation)));
    assert!(!allowed(9, 10, Some(&malformed_boot)));
    assert!(!allowed(u64::MAX, 0, None));
}

#[test]
fn late_acknowledgement_keeps_or_overrides_the_original_save_result() {
    use HomeEvidenceAction::{Finish, Retain};
    use HomeEvidenceSave::{Progress, Retention};
    use HomeProgressResult::{Applied, Unapplied};

    let plan = create_home_save::<u8, u8, u64>;
    assert_eq!(
        plan(Progress {
            result: Applied(2),
            acknowledgement: Some(41)
        }),
        Finish(Ok(2))
    );
    assert_eq!(
        plan(Progress {
            result: Unapplied(Err(17)),
            acknowledgement: Some(41)
        }),
        Retain {
            progress: Err(17),
            acknowledgement: 41
        }
    );
    assert_eq!(
        plan(Progress {
            result: Unapplied(Ok(4)),
            acknowledgement: None
        }),
        Finish(Ok(4))
    );
    assert_eq!(
        plan(Retention {
            progress: Ok(4),
            result: Ok(None)
        }),
        Finish(Ok(4))
    );
    assert_eq!(
        plan(Retention {
            progress: Err(17),
            result: Ok(None)
        }),
        Finish(Err(17))
    );
    assert_eq!(
        plan(Retention {
            progress: Err(17),
            result: Ok(Some(3))
        }),
        Finish(Ok(3))
    );
    assert_eq!(
        plan(Retention {
            progress: Err(17),
            result: Err(18)
        }),
        Finish(Err(18))
    );
}
