use cma_pools::{
    operator_write::*,
    selection::SelectedPoolShape,
    warm_pool::{
        WarmPoolAdmissionState, WarmPoolLane, WarmPoolMode, WarmPoolStatus, WarmPoolTarget,
        MAX_TARGET_REPLICAS,
    },
};

const MODES: [WarmPoolMode; 3] = [
    WarmPoolMode::LaneDefault,
    WarmPoolMode::OperatorCustom,
    WarmPoolMode::OnDemandCold,
];

fn serves(status: WarmPoolStatus) -> bool {
    match status {
        WarmPoolStatus::Preparing | WarmPoolStatus::Active => true,
        WarmPoolStatus::Draining | WarmPoolStatus::Removing | WarmPoolStatus::Retired => false,
    }
}

fn target(mode: WarmPoolMode, status: WarmPoolStatus, replicas: u32) -> WarmPoolTarget {
    WarmPoolTarget {
        pool_id: "pool".into(),
        shard_id: 0,
        lane_machine: false,
        mode,
        status,
        isolation_profile_sha256: "a".repeat(64),
        target_replicas: replicas,
        operator_replicas: None,
        active_claims: 0,
        release_seq: 1,
        retire_eligible_after_ms: None,
        last_detached_at_ms: 0,
        idle_ttl_ms: None,
        op_lease: None,
    }
}

#[test]
fn an_operator_request_names_everything_it_needs() {
    type Change = fn(&mut OperatorRequest<'static>);
    let full = OperatorRequest {
        subject: "subject",
        route: "route",
        key: Some("key"),
        pool: "pool",
        operation: "operation",
        owner: "owner",
    };
    assert!(operator_request_complete(&full));
    assert!(operator_request_complete(&OperatorRequest {
        key: None,
        ..full
    }));
    let changes: [(&str, Change); 6] = [
        ("subject", |request| request.subject = ""),
        ("route", |request| request.route = ""),
        ("key", |request| request.key = Some("")),
        ("pool", |request| request.pool = ""),
        ("operation", |request| request.operation = ""),
        ("owner", |request| request.owner = ""),
    ];
    for (case, change) in changes {
        let mut request = full;
        change(&mut request);
        assert!(!operator_request_complete(&request), "{case}");
    }
}

#[test]
fn a_stored_key_answers_only_its_own_request() {
    use OperatorReplay::*;
    for (stored, asked, settled, answer) in [
        ("digest", "digest", false, Accepted),
        ("digest", "digest", true, Settled),
        ("digest", "other", false, OtherRequest),
        ("digest", "other", true, OtherRequest),
        ("digest", "", true, OtherRequest),
        ("", "digest", false, OtherRequest),
    ] {
        assert_eq!(operator_replay(stored, asked, settled), answer);
    }
}

#[test]
fn only_a_serving_target_takes_a_new_size() {
    for status in WarmPoolStatus::ALL {
        for mode in MODES {
            for replicas in [0, 1, MAX_TARGET_REPLICAS, MAX_TARGET_REPLICAS + 1] {
                let fits = replicas <= MAX_TARGET_REPLICAS
                    && (mode != WarmPoolMode::OnDemandCold || replicas == 0);
                let mut state = WarmPoolAdmissionState::new(status, mode);
                for claims in [0, 7] {
                    state.active_claims = claims;
                    assert_eq!(
                        resize_admitted(state, replicas),
                        serves(status) && fits,
                        "{state:?} {replicas}"
                    );
                }
                state.violates_lane_minimum_replicas = true;
                assert!(!resize_admitted(state, replicas), "{state:?} {replicas}");
            }
        }
    }
}

#[test]
fn a_new_size_checks_the_revision_then_the_state() {
    use ResizeStart::*;
    for status in WarmPoolStatus::ALL {
        let stored = StoredSize {
            status,
            mode: WarmPoolMode::LaneDefault,
            revision: 4,
            replicas: 3,
        };
        for expected in [Some(3), Some(5), Some(u64::MAX)] {
            for wanted in [None, Some(0), Some(MAX_TARGET_REPLICAS + 1)] {
                assert_eq!(resize_start(stored, expected, wanted), OtherRevision);
            }
        }
        for expected in [None, Some(4)] {
            for (wanted, answer) in [
                (None, Write { replicas: 3 }),
                (Some(0), AskLane { replicas: 0 }),
                (Some(3), AskLane { replicas: 3 }),
                (Some(8), AskLane { replicas: 8 }),
                (Some(MAX_TARGET_REPLICAS + 1), NotWritable),
            ] {
                let answer = if serves(status) { answer } else { NotWritable };
                assert_eq!(resize_start(stored, expected, wanted), answer, "{status:?}");
            }
        }
    }
}

#[test]
fn only_the_selected_target_grows() {
    use ResizeSelection::*;
    for mode in MODES {
        for (stored, replicas, answer) in [
            (None, 0, Publish),
            (None, 2, Publish),
            (Some(2), 2, Keep),
            (Some(0), 0, Keep),
            (Some(2), 3, Publish),
            (Some(2), 0, Publish),
        ] {
            assert_eq!(
                resize_selection(Some("pool"), "pool", mode, stored, replicas),
                answer
            );
        }
        for selected in [None, Some("other"), Some("")] {
            for stored in [None, Some(0), Some(2)] {
                let zero = if mode == WarmPoolMode::OperatorCustom {
                    Keep
                } else {
                    NotWritable
                };
                for (replicas, answer) in [(0, zero), (1, NotWritable), (2, NotWritable)] {
                    assert_eq!(
                        resize_selection(selected, "pool", mode, stored, replicas),
                        answer,
                        "{selected:?} {mode:?} {stored:?} {replicas}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_selected_pool_has_an_image_and_a_spare() {
    for (image, replicas, valid) in [
        ("image", 0, false),
        ("image", 1, true),
        ("image", MAX_TARGET_REPLICAS, true),
        ("image", MAX_TARGET_REPLICAS + 1, false),
        ("", 1, false),
    ] {
        assert_eq!(
            selected_size_valid(image, replicas),
            valid,
            "{image} {replicas}"
        );
    }
}

#[test]
fn a_selection_checks_the_lane_before_the_image() {
    use SelectionStep::*;
    let lane = WarmPoolLane::Agent;
    for (active, step) in [
        (None, FindCustomPool),
        (Some("image"), FindCustomPool),
        (Some("other"), OtherImage),
    ] {
        assert_eq!(selection_step(lane, active, None, "image"), step);
    }
    for status in WarmPoolStatus::ALL {
        for mode in MODES {
            for replicas in [0, 1] {
                let row = target(mode, status, replicas);
                let serving = Some(ServingPool {
                    target: &row,
                    image: "image",
                });
                let sound = serves(status) && mode == WarmPoolMode::LaneDefault;
                let same = if replicas > 0 { Select } else { FindCustomPool };
                for (lane, active, image, step) in [
                    (lane, Some("image"), "image", same),
                    (lane, Some("image"), "other", OtherImage),
                    (lane, Some("other"), "other", Ambiguous),
                    (lane, None, "image", Ambiguous),
                    (WarmPoolLane::Machine, Some("image"), "image", Ambiguous),
                ] {
                    let step = if sound { step } else { Ambiguous };
                    assert_eq!(
                        selection_step(lane, active, serving, image),
                        step,
                        "{lane:?} {active:?} {image} {status:?} {mode:?} {replicas}"
                    );
                }
            }
        }
    }
}

#[test]
fn the_configuration_is_the_requested_one() {
    for (id, image, cpu_millis, memory_mib, agrees) in [
        ("pool", "image", 1, 1, true),
        ("other", "image", 1, 1, false),
        ("pool", "other", 1, 1, false),
        ("pool", "image", 0, 1, false),
        ("pool", "image", 1, 0, false),
    ] {
        let shape = SelectedPoolShape {
            id,
            image,
            cpu_millis,
            memory_mib,
        };
        assert_eq!(
            selected_configuration_agrees(&shape, "pool", "image"),
            agrees,
            "{id} {image} {cpu_millis} {memory_mib}"
        );
    }
}

#[test]
fn a_stored_target_is_selected_again_only_with_its_own_shape() {
    let binding = |same_digest, same_spec, same_policy| StoredShape::Binding {
        same_digest,
        same_spec,
        same_policy,
    };
    for status in WarmPoolStatus::ALL {
        for mode in MODES {
            let row = target(mode, status, 1);
            for (shape, same) in [
                (StoredShape::Configuration { same: true }, true),
                (StoredShape::Configuration { same: false }, false),
                (binding(true, true, true), true),
                (binding(false, true, true), false),
                (binding(true, false, true), false),
                (binding(true, true, false), false),
                (StoredShape::Missing, false),
            ] {
                assert_eq!(
                    existing_pool_agrees(WarmPoolLane::Agent, &row, shape),
                    serves(status) && same,
                    "{status:?} {mode:?} {shape:?}"
                );
                assert!(!existing_pool_agrees(WarmPoolLane::Machine, &row, shape));
            }
        }
    }
}

#[test]
fn the_replaced_pool_keeps_its_own_name() {
    for (digest, image, agrees) in [
        ("pool", "image", true),
        ("other", "image", false),
        ("pool", "other", false),
        ("other", "other", false),
    ] {
        assert_eq!(
            replaced_pool_agrees(digest, image, "pool", "image"),
            agrees,
            "{digest} {image}"
        );
    }
}
