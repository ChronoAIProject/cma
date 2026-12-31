use cma_usage::measured_prepare_rules::*;

#[test]
fn close_delay_precedes_the_minute_boundary() {
    assert_eq!(measured_prepare_boundary(119, 120), 0);
    assert_eq!(measured_prepare_boundary(179, 120), 0);
    assert_eq!(measured_prepare_boundary(180, 120), 60);
    let safely_elapsed = u64::MAX - 120;
    assert_eq!(
        measured_prepare_boundary(u64::MAX, 120),
        safely_elapsed - safely_elapsed % 60
    );
}

#[test]
fn automatic_replay_keeps_capture_floor_and_forward_order() {
    let now = 2_595_600;
    assert_eq!(
        measured_prepare_minute(now, 4_500, 2_595_480, 3_000, false),
        Some(MeasuredPrepareMinute {
            minute: 4_500,
            replay: true
        }),
    );
    assert_eq!(
        measured_prepare_minute(now, 60, 2_595_480, 3_000, false),
        Some(MeasuredPrepareMinute {
            minute: 3_600,
            replay: true
        }),
    );
    assert_eq!(
        measured_prepare_minute(now, 4_500, 9_000, 3_000, false),
        Some(MeasuredPrepareMinute {
            minute: 9_000,
            replay: false
        }),
    );
    assert_eq!(
        measured_prepare_minute(now, 4_500, 4_500, 3_000, true),
        Some(MeasuredPrepareMinute {
            minute: 4_500,
            replay: false
        }),
    );
    assert_eq!(
        measured_prepare_minute(now, 4_500, 2_595_480, 2_595_480, true),
        None
    );
}

#[test]
fn binding_header_requires_exact_fields_and_signed_revision() {
    let mut decoded = MeasuredDecodedBinding {
        id: "binding",
        revision: i64::MAX as u64,
        physical_key: "physical",
    };
    let mut stored = MeasuredStoredBinding {
        id: Some("binding"),
        revision: Some(i64::MAX),
        physical_key: Some("physical"),
    };
    assert!(measured_prepare_binding_header(&stored, &decoded));
    stored.physical_key = Some("foreign");
    assert!(!measured_prepare_binding_header(&stored, &decoded));
    stored.physical_key = Some("physical");
    stored.id = None;
    assert!(!measured_prepare_binding_header(&stored, &decoded));
    stored.id = Some("binding");
    stored.revision = Some(i64::MAX - 1);
    assert!(!measured_prepare_binding_header(&stored, &decoded));
    stored.revision = None;
    decoded.revision += 1;
    assert!(!measured_prepare_binding_header(&stored, &decoded));
}

#[test]
fn runtime_preserves_incarnation_and_hold_order() {
    assert_eq!(
        measured_prepare_runtime_merge((Some("runtime"), Some(4)), (None, None)),
        MeasuredResourceMerge {
            use_incoming: false,
            hold: Some("mixed_runtime_incarnations")
        },
    );
    assert_eq!(
        measured_prepare_runtime_merge((None, None), (Some("runtime"), None)),
        MeasuredResourceMerge {
            use_incoming: true,
            hold: Some("logical_runtime_missing")
        },
    );
    assert_eq!(
        measured_prepare_runtime_merge((Some("runtime"), Some(4)), (Some("runtime"), Some(4))),
        MeasuredResourceMerge {
            use_incoming: true,
            hold: None
        },
    );
}

#[test]
fn home_requires_the_original_generation() {
    assert_eq!(
        measured_prepare_home_merge(
            (Some("home"), Some("generation-1")),
            (Some("home"), Some("generation-2")),
        ),
        MeasuredResourceMerge {
            use_incoming: false,
            hold: Some("mixed_home_incarnations")
        },
    );
    assert_eq!(
        measured_prepare_home_merge((Some("home"), Some("generation-1")), (None, None)),
        MeasuredResourceMerge {
            use_incoming: false,
            hold: Some("mixed_home_incarnations")
        },
    );
    assert_eq!(
        measured_prepare_home_merge((None, None), (Some("home"), None)),
        MeasuredResourceMerge {
            use_incoming: true,
            hold: Some("logical_home_missing")
        },
    );
    assert_eq!(
        measured_prepare_home_merge(
            (Some("home"), Some("generation-1")),
            (Some("home"), Some("generation-1")),
        ),
        MeasuredResourceMerge {
            use_incoming: true,
            hold: None
        },
    );
}

fn subject(owner: &str) -> MeasuredCaptureSubject<'_> {
    MeasuredCaptureSubject {
        stream: "stream",
        owner,
        sandbox: "sandbox",
    }
}

fn capture(owner: &str, from: u64, to: u64) -> MeasuredLifecycleCapture<'_> {
    MeasuredLifecycleCapture {
        subject: subject(owner),
        time: cma_usage::sandbox_metrics::Range { from, to },
        source_gap: true,
        running: true,
        disk_gib: 1,
        resource: MeasuredPrepareResource {
            runtime_id: Some("runtime"),
            runtime_generation: Some(4),
            home_id: Some("home"),
            home_generation: Some("generation"),
        },
    }
}

#[test]
fn capture_keeps_original_resource_hold_order() {
    use cma_usage::sandbox_metrics::Range;

    let state = MeasuredLifecycleState {
        resource: MeasuredPrepareResource {
            runtime_id: Some("retained-runtime"),
            runtime_generation: Some(3),
            home_id: Some("home"),
            home_generation: Some("retained-generation"),
        },
        covered_until: 60,
        hold: None,
    };
    let window = Range { from: 60, to: 120 };
    let step = measured_prepare_lifecycle_step(
        &subject("owner"),
        window,
        state,
        &capture("owner", 50, 80),
    )
    .unwrap();
    assert_eq!(step.compute, Some(Range { from: 60, to: 80 }));
    assert_eq!(step.home, Some(Range { from: 60, to: 80 }));
    assert_eq!(step.state.resource.runtime_id, Some("retained-runtime"));
    assert_eq!(
        step.state.resource.home_generation,
        Some("retained-generation")
    );
    assert_eq!(step.state.covered_until, 80);
    assert_eq!(step.state.hold, Some("mixed_home_incarnations"));
    assert!(measured_prepare_lifecycle_step(
        &subject("owner"),
        window,
        state,
        &capture("foreign", 60, 120)
    )
    .is_none());
}

#[test]
fn lifecycle_rejects_foreign_and_overrides_earlier_holds_at_minute_end() {
    use cma_usage::sandbox_metrics::Range;

    let window = Range { from: 60, to: 120 };
    let subject = subject("owner");
    let incomplete =
        measured_prepare_lifecycle(&subject, window, &[capture("owner", 60, 80)]).unwrap();
    assert_eq!(incomplete.compute, vec![Range { from: 60, to: 80 }]);
    assert_eq!(incomplete.hold, Some("lifecycle_incomplete"));
    let complete = measured_prepare_lifecycle(
        &subject,
        window,
        &[capture("owner", 55, 80), capture("owner", 80, 125)],
    )
    .unwrap();
    assert_eq!(
        complete.home,
        vec![Range { from: 60, to: 80 }, Range { from: 80, to: 120 }]
    );
    assert_eq!(complete.hold, Some("lifecycle_gap"));
    assert!(measured_prepare_lifecycle(&subject, window, &[capture("foreign", 60, 120)]).is_none());
}

#[test]
fn allocated_stream_must_keep_its_source_scope() {
    let expected = MeasuredPrepareSource {
        epoch: "epoch",
        owner: "owner",
        namespace: "namespace",
    };
    assert!(measured_prepare_source(&expected, &expected));
    for wrong in [
        MeasuredPrepareSource {
            epoch: "foreign",
            owner: "owner",
            namespace: "namespace",
        },
        MeasuredPrepareSource {
            epoch: "epoch",
            owner: "foreign",
            namespace: "namespace",
        },
        MeasuredPrepareSource {
            epoch: "epoch",
            owner: "owner",
            namespace: "foreign",
        },
    ] {
        assert!(!measured_prepare_source(&expected, &wrong));
    }
}

#[test]
fn observer_revision_preserves_zero_and_rejects_negative_values() {
    assert_eq!(measured_prepare_revision(i64::MIN), None);
    assert_eq!(measured_prepare_revision(-1), None);
    assert_eq!(measured_prepare_revision(0), Some(0));
    assert_eq!(measured_prepare_revision(i64::MAX), Some(i64::MAX));
}

#[test]
fn inventory_bounds_distinguish_existing_rows_from_bridge_insertion() {
    assert!(measured_prepare_inventory(64, false));
    assert!(!measured_prepare_inventory(65, false));
    assert!(!measured_prepare_inventory(64, true));
    assert!(measured_prepare_inventory(63, true));
    assert!(!measured_prepare_inventory(usize::MAX, true));
}

fn bridge_resource(generation: &str) -> MeasuredPrepareResource<'_> {
    MeasuredPrepareResource {
        runtime_id: Some("runtime"),
        runtime_generation: Some(4),
        home_id: Some("home"),
        home_generation: Some(generation),
    }
}

#[test]
fn bridge_matches_the_exact_requested_resource() {
    let old = bridge_resource("h0");
    let new = bridge_resource("h1");
    assert!(measured_bridge_resource_match(old, new, false));
    assert!(!measured_bridge_resource_match(old, new, true));
    assert!(measured_bridge_resource_match(new, new, true));
    let foreign = MeasuredPrepareResource {
        runtime_generation: Some(5),
        ..old
    };
    assert!(!measured_bridge_resource_match(old, foreign, false));
    assert!(measured_bridge_resource_match(old, foreign, true));
}

#[test]
fn retained_capture_can_supply_residual_resource_authority() {
    let prior = [bridge_resource("h0"), bridge_resource("h1")];
    assert!(measured_prepare_retained_resource(
        &prior,
        bridge_resource("h1"),
        true
    ));
    assert!(!measured_prepare_retained_resource(
        &prior[..1],
        bridge_resource("h1"),
        true
    ));
    assert!(!measured_prepare_retained_resource(
        &[],
        bridge_resource("h1"),
        false
    ));
}

#[test]
fn bridge_residual_merge_precedes_final_identity_refusal() {
    let binding = MeasuredPrepareBridgeBinding {
        id: "binding",
        physical_key: "physical",
        sandbox: "sandbox",
        owner: "owner",
    };
    let wrong = MeasuredPrepareBridgeBinding {
        id: "binding",
        physical_key: "foreign",
        sandbox: "sandbox",
        owner: "owner",
    };
    let old = bridge_resource("h0");
    let current = bridge_resource("h1");
    let captures = [current];
    assert_eq!(
        measured_prepare_bridge(&binding, &wrong, old, current, &captures, true),
        MeasuredPrepareBridgePlan {
            merge_resource: true,
            retain_proof: false
        },
    );
    assert_eq!(
        measured_prepare_bridge(&binding, &binding, old, current, &captures, true),
        MeasuredPrepareBridgePlan {
            merge_resource: true,
            retain_proof: true
        },
    );
    assert_eq!(
        measured_prepare_bridge(&binding, &binding, current, current, &[], true),
        MeasuredPrepareBridgePlan {
            merge_resource: false,
            retain_proof: true
        },
    );
    assert_eq!(
        measured_prepare_bridge(&binding, &binding, old, current, &[], true),
        MeasuredPrepareBridgePlan {
            merge_resource: false,
            retain_proof: false
        },
    );
}
