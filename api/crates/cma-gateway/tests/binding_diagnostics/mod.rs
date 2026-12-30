use cma_gateway::binding_diagnostics::{bound_reports, validate_sample, MAX_REPORT_BYTES};
use layer2_core::{
    binding_diagnostics::{
        BindingDiagnosticsError, BindingHold, BindingHoldReport, BindingHoldSample, HoldPhase,
        HoldReason,
    },
    SandboxId, SubjectId,
};

const CLOCK: u64 = 12_999;

fn hold(id: &str) -> BindingHold {
    BindingHold {
        sandbox_id: SandboxId(id.into()),
        owner: SubjectId("fixture-owner".into()),
        reason: HoldReason::Unavailable,
        phase: HoldPhase::Retrying,
        first_held_at: "1970-01-01T00:00:06Z".into(),
        attempts: 1,
        retry_not_before: None,
        adapter_error_class: None,
    }
}

#[test]
fn diagnostic_sample_checks_age_count_and_exact_phase() {
    let mut sample = BindingHoldSample {
        observed_at: "1970-01-01T00:00:07Z".into(),
        truncated: false,
        holds: (0..64).map(|n| hold(&format!("fixture-{n}"))).collect(),
    };
    assert!(validate_sample(&sample, || Some(CLOCK)).is_ok());
    assert!(matches!(
        validate_sample(&sample, || Some(13_000)),
        Err(BindingDiagnosticsError::Unavailable)
    ));
    assert!(matches!(
        validate_sample(&sample, || Some(6_999)),
        Err(BindingDiagnosticsError::Unavailable)
    ));
    sample.holds.push(hold("one-too-many"));
    assert!(validate_sample(&sample, || Some(CLOCK)).is_err());
    sample.holds.truncate(1);
    sample.holds[0].phase = HoldPhase::Deferred;
    assert!(validate_sample(&sample, || Some(CLOCK)).is_err());
    sample.holds[0].retry_not_before = Some("1970-01-01T00:05:08Z".into());
    assert!(validate_sample(&sample, || Some(CLOCK)).is_ok());
    sample.holds[0].retry_not_before = Some("1970-01-01T00:05:09Z".into());
    assert!(validate_sample(&sample, || Some(CLOCK)).is_err());
    sample.holds[0].phase = HoldPhase::Retrying;
    sample.holds[0].retry_not_before = Some("1970-01-01T00:05:08Z".into());
    assert!(validate_sample(&sample, || Some(CLOCK)).is_err());
    sample.holds[0].retry_not_before = None;
    let duplicate = sample.holds[0].clone();
    sample.holds.push(duplicate);
    assert!(validate_sample(&sample, || Some(CLOCK)).is_err());
    sample.holds.truncate(1);
    sample.holds[0].owner = SubjectId("id\u{0085}".into());
    assert!(validate_sample(&sample, || Some(CLOCK)).is_err());
    sample.holds[0].owner = SubjectId("id ".into());
    assert!(validate_sample(&sample, || Some(CLOCK)).is_ok());
    sample.observed_at = "invalid".into();
    assert!(validate_sample(&sample, || panic!(
        "invalid observations do not read the clock"
    ))
    .is_err());
}

#[test]
fn diagnostic_reports_retain_one_ordered_prefix() {
    let exact_template = hold("");
    let base = serde_json::to_vec(&exact_template).unwrap().len();
    let exact = hold(&"a".repeat(MAX_REPORT_BYTES - 1024 - 3 * 256 - base - 1));
    let mut reports = [
        BindingHoldReport {
            reporter: "reporter-1".into(),
            sample: BindingHoldSample {
                observed_at: "1970-01-01T00:00:07Z".into(),
                truncated: false,
                holds: vec![exact.clone()],
            },
        },
        BindingHoldReport {
            reporter: "reporter-2".into(),
            sample: BindingHoldSample {
                observed_at: "1970-01-01T00:00:07Z".into(),
                truncated: false,
                holds: vec![hold("discarded-first"), hold("discarded-second")],
            },
        },
        BindingHoldReport {
            reporter: "reporter-3".into(),
            sample: BindingHoldSample {
                observed_at: "1970-01-01T00:00:07Z".into(),
                truncated: false,
                holds: vec![hold("discarded-third")],
            },
        },
    ];
    bound_reports(&mut reports).unwrap();
    assert_eq!(reports[0].sample.holds, vec![exact]);
    assert!(!reports[0].sample.truncated);
    assert_eq!(reports[1].reporter, "reporter-2");
    assert_eq!(reports[2].reporter, "reporter-3");
    assert!(reports[1..]
        .iter()
        .all(|report| report.sample.truncated && report.sample.holds.is_empty()));
}
