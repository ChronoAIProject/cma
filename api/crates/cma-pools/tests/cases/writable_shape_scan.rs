use cma_pools::{
    warm_pool::{WarmPoolLane::*, WarmPoolMode::*, WarmPoolStatus, WarmPoolStatus::*},
    writable_shape_scan::{ShapeFit, StoredShape, WritableShapeScan, WritableShapeStep},
    WritablePoolShape,
};

/// The answer over `rows` in this order, and how many of them were read.
fn choose(selected: Option<&str>, rows: &[StoredShape<'_>]) -> (WritablePoolShape, usize) {
    let mut scan = WritableShapeScan::start(Agent, selected);
    for (at, row) in rows.iter().enumerate() {
        scan = match scan.read(*row) {
            WritableShapeStep::Found(answer) => return (answer, at + 1),
            WritableShapeStep::Read(next) => next,
        };
    }
    (scan.finish(), rows.len())
}

fn cold(pool_id: &str, status: WarmPoolStatus, generation: u64) -> StoredShape<'_> {
    StoredShape {
        configuration: Some(fit(generation)),
        binding: None,
        lane: Agent,
        mode: OnDemandCold,
        status,
        replicas: 0,
        pool_id,
    }
}

fn fit(generation: u64) -> ShapeFit {
    ShapeFit {
        generation,
        same_shape: true,
        same_policy: true,
    }
}

fn live(pool_id: &str, active: bool) -> WritablePoolShape {
    WritablePoolShape::Live {
        pool_id: pool_id.into(),
        active,
    }
}

/// Every order of `rows`.
fn orders<'a>(rows: &[StoredShape<'a>]) -> Vec<Vec<StoredShape<'a>>> {
    if rows.is_empty() {
        return vec![Vec::new()];
    }
    (0..rows.len())
        .flat_map(|first| {
            let mut rest = rows.to_vec();
            let row = rest.remove(first);
            orders(&rest).into_iter().map(move |mut order| {
                order.insert(0, row);
                order
            })
        })
        .collect()
}

#[test]
fn no_stored_target_gives_the_first_generation() {
    assert_eq!(
        choose(None, &[]),
        (WritablePoolShape::Absent { next_generation: 0 }, 0)
    );
}

#[test]
fn the_best_cold_target_wins_in_every_order() {
    for (rows, expected) in [
        // An active target before a newer one that still prepares.
        (
            vec![cold("a", Active, 1), cold("b", Preparing, 9)],
            live("a", true),
        ),
        // The newer one of two active targets, then the later ID.
        (
            vec![
                cold("a", Active, 1),
                cold("b", Active, 2),
                cold("z", Preparing, 9),
            ],
            live("b", true),
        ),
        (
            vec![
                cold("a", Preparing, 3),
                cold("c", Preparing, 3),
                cold("b", Preparing, 3),
            ],
            live("c", false),
        ),
        // A target that leaves does not hide one that serves.
        (
            vec![
                cold("a", Draining, 7),
                cold("b", Preparing, 1),
                cold("c", Retired, 9),
            ],
            live("b", false),
        ),
        (
            vec![cold("a", Removing, 7), cold("b", Retired, 9)],
            WritablePoolShape::Transitioning,
        ),
        (
            vec![
                cold("a", Retired, 7),
                cold("b", Retired, 2),
                cold("c", Retired, 4),
            ],
            WritablePoolShape::Absent { next_generation: 8 },
        ),
        (
            vec![cold("a", Retired, u64::MAX), cold("b", Retired, 0)],
            WritablePoolShape::Absent {
                next_generation: u64::MAX,
            },
        ),
    ] {
        for order in orders(&rows) {
            assert_eq!(choose(None, &order), (expected.clone(), order.len()));
        }
    }
}

#[test]
fn every_target_of_the_shape_occupies_its_generation() {
    let other_lane = StoredShape {
        lane: Machine,
        ..cold("a", Active, 7)
    };
    let custom = StoredShape {
        mode: OperatorCustom,
        ..cold("b", Active, 5)
    };
    let other = |same_shape, same_policy| StoredShape {
        configuration: Some(ShapeFit {
            generation: 20,
            same_shape,
            same_policy,
        }),
        ..cold("c", Active, 20)
    };
    for (rows, next_generation) in [
        (vec![other_lane, custom], 8),
        (vec![other(true, false), custom], 6),
        (vec![other(false, true), other_lane], 8),
        (vec![other(false, false)], 0),
        (
            vec![StoredShape {
                configuration: None,
                ..cold("d", Active, 9)
            }],
            0,
        ),
    ] {
        for order in orders(&rows) {
            assert_eq!(
                choose(None, &order).0,
                WritablePoolShape::Absent { next_generation }
            );
        }
    }
}

#[test]
fn a_recorded_configuration_counts_before_the_binding() {
    let bound = StoredShape {
        configuration: None,
        binding: Some(fit(3)),
        ..cold("a", Active, 0)
    };
    let unfit = StoredShape {
        configuration: Some(ShapeFit {
            same_shape: false,
            ..fit(4)
        }),
        ..bound
    };
    let both = StoredShape {
        configuration: Some(fit(4)),
        status: Retired,
        ..bound
    };
    assert_eq!(choose(None, &[bound]).0, live("a", true));
    assert_eq!(
        choose(None, &[unfit]).0,
        WritablePoolShape::Absent { next_generation: 0 }
    );
    assert_eq!(
        choose(None, &[both]).0,
        WritablePoolShape::Absent { next_generation: 5 }
    );
}

#[test]
fn the_selected_default_ends_the_reading() {
    let default = |pool_id, status| StoredShape {
        mode: LaneDefault,
        replicas: 2,
        ..cold(pool_id, status, 1)
    };
    let newer = cold("z", Active, 9);
    let selected = Some("a");
    for (rows, expected) in [
        (vec![default("a", Active), newer], (live("a", true), 1)),
        (
            vec![newer, default("a", Preparing), newer],
            (live("a", false), 2),
        ),
        // Another default, a disabled one and one that drains do not end it.
        (vec![default("b", Active), newer], (live("z", true), 2)),
        (
            vec![
                StoredShape {
                    replicas: 0,
                    ..default("a", Active)
                },
                newer,
            ],
            (live("z", true), 2),
        ),
        (vec![default("a", Draining), newer], (live("z", true), 2)),
    ] {
        assert_eq!(choose(selected, &rows), expected);
    }
    assert_eq!(
        choose(None, &[default("a", Active)]).0,
        WritablePoolShape::Absent { next_generation: 2 }
    );
}
