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
fn measured_writer_floor_keeps_absence_distinct_from_unreadable() {
    use cma_ops::measured_capture_rules::{measured_writer_floor, AUTHORITY};

    assert_eq!(
        measured_writer_floor::<_, ()>(Ok(Some("original"))),
        Ok(Some("original"))
    );
    assert_eq!(measured_writer_floor::<_, ()>(Ok(Some(""))), Ok(Some("")));
    assert_eq!(measured_writer_floor::<&str, ()>(Ok(None)), Ok(None));
    assert_eq!(measured_writer_floor::<&str, ()>(Err(())), Err(AUTHORITY));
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
    let pvc_only = MeasuredSourceIdentity {
        pvc: Some("pvc"),
        retained_pvc: "pvc",
        pod: Some("foreign-pod"),
        retained_pod: Some("pod"),
        container: Some("container"),
        retained_container: Some("container"),
    };
    assert!(measured_source_identity(true, pvc_only));
    assert!(!measured_source_identity(false, pvc_only));
    let compute_only = MeasuredSourceIdentity {
        pvc: None,
        pod: Some("pod"),
        ..pvc_only
    };
    assert!(measured_source_identity(false, compute_only));
    assert!(!measured_source_identity(true, compute_only));
    for invalid_compute in [
        MeasuredSourceIdentity { container: Some("changed"), ..compute_only },
        MeasuredSourceIdentity { pod: Some("other"), ..compute_only },
        MeasuredSourceIdentity { pod: None, retained_pod: None, ..compute_only },
        MeasuredSourceIdentity { container: None, retained_container: None, ..compute_only },
        MeasuredSourceIdentity { container: None, ..compute_only },
    ] {
        assert!(!measured_source_identity(false, invalid_compute));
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
