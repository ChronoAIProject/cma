use std::cell::RefCell;

use cma_operation_runner::fenced_timeout::{
    revive_paused_plan::{ReviveFollowup, prepare_revive_paused_plan},
    revive_rules::ReviveRollbackPublication::{AdvanceSource, KeepSource},
};
use cma_sandbox_domain::{runtime_binding::RuntimeBinding, status::SandboxStatus};

#[test]
fn paused_revive_stages_exact_changes_and_returns_the_first_refusal() {
    const REQUESTED: &str = "2027-01-02T05:00:00Z";
    const AT: &str = "2027-01-02T05:01:00Z";
    let trace = RefCell::new(Vec::new());
    for (publication, home, pin, started, (completed, failed), refuse, expected_trace) in [
        (
            None,
            Some(2),
            Some("image-2"),
            None,
            (None, None),
            Some("conflict"),
            vec![],
        ),
        (
            Some(KeepSource),
            Some(2),
            Some("other"),
            None,
            (None, None),
            None,
            vec!["stage", "clear", "pause", "validate"],
        ),
        (
            Some(AdvanceSource(3)),
            Some(2),
            Some("image-2"),
            None,
            (None, None),
            None,
            vec!["stage", "clear", "pause", "validate"],
        ),
        (
            Some(AdvanceSource(3)),
            None,
            Some("image-2"),
            Some(AT),
            (None, None),
            Some("clear"),
            vec!["stage", "clear"],
        ),
        (
            Some(KeepSource),
            Some(2),
            Some("image-2"),
            None,
            (Some(AT), None),
            Some("pause"),
            vec!["stage", "clear", "pause"],
        ),
        (
            Some(KeepSource),
            Some(2),
            Some("image-2"),
            None,
            (None, Some(AT)),
            None,
            vec!["stage", "clear", "pause", "validate"],
        ),
        (
            Some(KeepSource),
            Some(2),
            None,
            None,
            (None, None),
            Some("validate"),
            vec!["stage", "clear", "pause", "validate"],
        ),
    ] {
        let advance = publication == Some(AdvanceSource(3));
        let source = RuntimeBinding {
            boot_id: Some("prior-boot".into()),
            runtime_id: "retained".into(),
            runtime_version: "image-1".into(),
            provision_generation: Some(2),
            bound_at: REQUESTED.into(),
        };
        let request = ReviveFollowup {
            target: "image-2",
            requested_at: REQUESTED,
            started_at: started,
            completed_at: completed,
            failed_at: failed,
        };
        let result = prepare_revive_paused_plan::<_, u64, _>(
            publication,
            source.clone(),
            home,
            (pin, Some(request)),
            AT,
            "conflict",
            |changes| {
                trace.borrow_mut().push("stage");
                assert_eq!(changes.provision, None);
                assert_eq!(
                    changes.source,
                    advance.then_some(RuntimeBinding {
                        boot_id: None,
                        provision_generation: Some(3),
                        ..source
                    })
                );
                assert_eq!(changes.home_generation, home.filter(|_| advance).map(|_| 3));
                match changes.followup {
                    Some(failure) => {
                        assert_eq!(pin, Some("image-2"));
                        assert_eq!((started, completed, failed), (None, None, None));
                        assert_eq!(failure.started_at, REQUESTED);
                        assert_eq!(failure.failed_at, AT);
                        assert_eq!(failure.class, "runtime_update_failed");
                        assert_eq!(
                            failure.detail,
                            "the runtime revive before image update did not complete"
                        );
                    }
                    None => {
                        assert!(
                            pin != Some("image-2")
                                || started.is_some()
                                || completed.is_some()
                                || failed.is_some()
                        )
                    }
                }
                vec!["original", "staged"]
            },
            |(mut image, pin)| {
                trace.borrow_mut().push("clear");
                assert_eq!(image, ["original", "staged"]);
                assert_eq!(pin, None);
                image.push("cleared");
                if refuse == Some("clear") {
                    Err("clear")
                } else {
                    Ok(image)
                }
            },
            |(mut image, status, at)| {
                trace.borrow_mut().push("pause");
                assert_eq!(image, ["original", "staged", "cleared"]);
                assert_eq!((status, at), (SandboxStatus::Paused, AT));
                image.push("paused");
                if refuse == Some("pause") {
                    Err("pause")
                } else {
                    Ok(image)
                }
            },
            |image| {
                trace.borrow_mut().push("validate");
                assert_eq!(
                    image.as_slice(),
                    ["original", "staged", "cleared", "paused"]
                );
                if refuse == Some("validate") {
                    Err("validate")
                } else {
                    Ok(())
                }
            },
        );
        assert_eq!(trace.take(), expected_trace);
        assert_eq!(
            result,
            refuse.map_or_else(|| Ok(vec!["original", "staged", "cleared", "paused"]), Err)
        );
    }
}
