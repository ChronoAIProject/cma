use cma_ops::measured_capture_rules::*;

#[test]
fn measured_dispatch_preserves_envelopes() {
    let backfill = ["--measured-index-backfill", "retained"].map(str::to_owned);
    assert!(matches!(
        measured_route(&backfill),
        MeasuredRoute::Backfill(Some("retained"))
    ));
    let certify = ["--measured-index-certify"].map(str::to_owned);
    assert!(matches!(measured_route(&certify), MeasuredRoute::Certify));
    let malformed = ["--measured-index-certify", "extra"].map(str::to_owned);
    assert!(matches!(measured_route(&malformed), MeasuredRoute::Capture));
    let capture = ["--measured-capture", "sbx_fixture", "1", "901"].map(str::to_owned);
    let input = measured_window_input(&capture, false).unwrap();
    assert_eq!(
        (input.target, input.from, input.to),
        ("sbx_fixture", "1", "901")
    );
    assert!(measured_window_input(&capture, true).is_none());
    assert!(measured_target("sbx_A0", false));
    assert!(!measured_target("sbx_", false));
    assert!(!measured_target("sbx_A/0", false));
    assert!(!measured_target(&"a".repeat(63), true));
    assert!(measured_target(&"a".repeat(64), true));
    assert!(!measured_target(&"A".repeat(64), true));
    assert_eq!(
        measured_window(1, 901, 901),
        Some(MeasuredWindow { from: 1, to: 901 })
    );
    assert!(measured_window(1, 902, 902).is_none());
    assert!(measured_window(1, 2, 1).is_none());
    assert!(measured_window(2, 1, 2).is_none());
    let batch = ["--measured-period-replay", "input", "output"].map(str::to_owned);
    assert!(matches!(
        measured_route(&batch),
        MeasuredRoute::Batch(MeasuredBatch::Replay)
    ));
    let files = measured_batch_input(&batch).unwrap();
    assert_eq!((files.file, files.destination), ("input", "output"));
    assert!(measured_batch_input(&batch[..2]).is_none());
    assert!(!measured_enabled(None));
    assert!(measured_enabled(Some("true")));
    assert!(!measured_enabled(Some("TRUE")));
    assert_eq!(measured_deadline(MeasuredDeadline::Capture), 90);
    assert_eq!(measured_deadline(MeasuredDeadline::Preview), 30);
    assert_eq!(measured_deadline(MeasuredDeadline::Batch), 45);
    assert_eq!(measured_deadline(MeasuredDeadline::Index), 300);
    assert!(measured_cutoff(1000, 1));
    assert!(!measured_cutoff(1001, 1));
    assert!(!measured_cutoff(0, u64::MAX));
}

#[test]
fn measured_authority_cannot_bypass_generation_or_schema() {
    for manifest_grant in [false, true] {
        assert!(matches!(
            measured_index_authority(true, false, manifest_grant),
            MeasuredIndexAuthority::MissingGrant
        ));
        assert!(matches!(
            measured_index_authority(true, true, manifest_grant),
            MeasuredIndexAuthority::RequireSchema
        ));
    }
    for indexed_grant in [false, true] {
        assert!(matches!(
            measured_index_authority(false, indexed_grant, true),
            MeasuredIndexAuthority::CheckLegacyGeneration
        ));
        assert!(matches!(
            measured_index_authority(false, indexed_grant, false),
            MeasuredIndexAuthority::Ready
        ));
    }
    assert!(!measured_legacy_writer(true));
    assert!(measured_legacy_writer(false));
    assert!(measured_pending_schema(0));
    assert!(!measured_pending_schema(1));
    assert_eq!(
        measured_required_schema(MeasuredSchema::Capture, true),
        Ok(())
    );
    assert_eq!(
        measured_required_schema(MeasuredSchema::Capture, false),
        Err("measured custody requires its explicit schema migration")
    );
    assert_eq!(
        measured_required_schema(MeasuredSchema::Batch, false),
        Err("measured batch custody requires its explicit schema migration")
    );
    assert!(!measured_operator_authority(false));
    assert!(measured_operator_authority(true));
    assert!(measured_unique_output(false));
    assert!(!measured_unique_output(true));
}

#[test]
fn measured_snapshot_requires_verified_single_owner_with_overrun_witness() {
    assert_eq!(measured_observer_revision(None), None);
    assert_eq!(measured_observer_revision(Some(-1)), None);
    assert_eq!(measured_observer_revision(Some(0)), None);
    assert_eq!(measured_observer_revision(Some(1)), Some(1));
    assert_eq!(measured_binding_query_limit(), 17);
    for (count, sandbox, verified, first_owner, allowed) in [
        (0, "sandbox", true, None, true),
        (15, "sandbox", true, Some("owner"), true),
        (16, "sandbox", true, Some("owner"), false),
        (15, "other", true, Some("owner"), false),
        (15, "sandbox", false, Some("owner"), false),
        (15, "sandbox", true, Some("other"), false),
    ] {
        assert_eq!(
            measured_binding_observation(count, sandbox, "sandbox", verified, first_owner, "owner"),
            allowed
        );
    }
    assert!(measured_binding_set(1));
    assert!(!measured_binding_set(0));
}

#[test]
fn measured_selects_the_original_physical_source() {
    for volume in [false, true] {
        for home in [false, true] {
            assert_eq!(measured_source_metric(volume, home), volume == home);
        }
    }
    assert_eq!(measured_source_name(true, "pvc", Some("pod")), Some("pvc"));
    assert_eq!(measured_source_name(false, "pvc", Some("pod")), Some("pod"));
    assert_eq!(measured_source_name(false, "pvc", None), None);
    assert!(measured_active_window(MeasuredWindow { from: 1, to: 2 }));
    assert!(!measured_active_window(MeasuredWindow { from: 2, to: 2 }));
    assert!(measured_source_identity(MeasuredSourceIdentity::Volume {
        actual: Some("pvc"),
        retained: "pvc"
    }));
    assert!(!measured_source_identity(MeasuredSourceIdentity::Volume {
        actual: None,
        retained: "pvc"
    }));
    for (pod, retained_pod, container, retained_container, expected) in [
        (
            Some("pod"),
            Some("pod"),
            Some("container"),
            Some("container"),
            true,
        ),
        (
            Some("pod"),
            Some("pod"),
            Some("changed"),
            Some("container"),
            false,
        ),
        (
            Some("other"),
            Some("pod"),
            Some("container"),
            Some("container"),
            false,
        ),
        (None, None, Some("container"), Some("container"), false),
        (Some("pod"), Some("pod"), None, None, false),
    ] {
        assert_eq!(
            measured_source_identity(MeasuredSourceIdentity::Compute {
                pod,
                retained_pod,
                container,
                retained_container
            }),
            expected
        );
    }
}

#[test]
fn measured_capture_does_not_admit_empty_or_over_budget_results() {
    assert!(measured_no_observations(0));
    assert!(!measured_no_observations(1));
    assert!(measured_observation_budget(2047, 1));
    assert!(measured_observation_budget(2048, 0));
    assert!(!measured_observation_budget(2047, 2));
    assert!(!measured_observation_budget(usize::MAX, 1));
}
