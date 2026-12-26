use crate::{cloned, distinct};
use cma_types::*;
use std::time::{Duration, Instant};

fn memory(at: Instant) -> PressureSample {
    PressureSample {
        occupancy_permille: Some(820),
        used_bytes: 82,
        limit_bytes: Some(100),
        at,
    }
}

fn cpu(at: Instant) -> CpuPressureSample {
    CpuPressureSample {
        occupancy_permille: Some(900),
        used_millis: 90,
        limit_millis: Some(100),
        at,
    }
}

#[test]
fn monitor_abandon_keeps_the_units_of_both_peaks() {
    let policy = MemoryPressurePolicy::new(800, 700, 2, 2, 60).unwrap();
    let t = Instant::now();
    let mut monitor = PressureMonitor::default();
    let mut read = || monitor.evaluate(&cpu(t), &memory(t), &policy, &policy);
    assert_eq!(read(), PressureEdges::default());
    assert_eq!(
        read(),
        PressureEdges {
            cpu: Some(CpuPressureTransition::Opened {
                used_millis: 90,
                limit_millis: 100,
                occupancy_permille: 900,
            }),
            memory: Some(PressureTransition::Opened {
                used_bytes: 82,
                limit_bytes: 100,
                occupancy_permille: 820,
            }),
        }
    );
    let end = t + Duration::from_secs(4);
    assert_eq!(
        monitor.abandon(end),
        PressureEdges {
            cpu: Some(CpuPressureTransition::Closed {
                peak_millis: 90,
                limit_millis: 100,
                peak_permille: 900,
                duration_seconds: 4,
            }),
            memory: Some(PressureTransition::Closed {
                peak_bytes: 82,
                limit_bytes: 100,
                peak_permille: 820,
                duration_seconds: 4,
            }),
        }
    );
    assert_eq!(monitor.abandon(end), PressureEdges::default());
}

#[test]
fn independent_peak_units_and_missing_cpu_samples() {
    let policy = MemoryPressurePolicy::new(800, 700, 2, 2, 60).unwrap();
    let t = Instant::now();
    let mut mem = MemoryPressure::default();
    assert_eq!(mem.evaluate(&memory(t), &policy), None);
    assert_eq!(
        mem.evaluate(&memory(t), &policy),
        Some(PressureTransition::Opened {
            used_bytes: 82,
            limit_bytes: 100,
            occupancy_permille: 820,
        })
    );
    assert_eq!(
        mem.abandon(t),
        Some(PressureTransition::Closed {
            peak_bytes: 82,
            limit_bytes: 100,
            peak_permille: 820,
            duration_seconds: 0,
        })
    );
    for (readings, expected_peak) in [(&[(95, 950)][..], 950), (&[(95, 950), (94, 970)][..], 970)] {
        let mut processor = CpuPressure::default();
        for sample in [
            cpu(t),
            CpuPressureSample {
                occupancy_permille: None,
                ..cpu(t)
            },
            CpuPressureSample {
                limit_millis: None,
                ..cpu(t)
            },
        ] {
            assert_eq!(processor.evaluate(&sample, &policy), None);
        }
        assert_eq!(
            processor.evaluate(&cpu(t), &policy),
            Some(CpuPressureTransition::Opened {
                used_millis: 90,
                limit_millis: 100,
                occupancy_permille: 900,
            })
        );
        for &(used, occupancy) in readings {
            let sample = CpuPressureSample {
                used_millis: used,
                occupancy_permille: Some(occupancy),
                ..cpu(t)
            };
            assert_eq!(processor.evaluate(&sample, &policy), None);
        }
        assert_eq!(
            processor.abandon(t),
            Some(CpuPressureTransition::Closed {
                peak_millis: 95,
                limit_millis: 100,
                peak_permille: expected_peak,
                duration_seconds: 0,
            })
        );
    }
}

#[test]
fn unequal_dwell_and_normal_close() {
    let t = Instant::now();
    let policy = MemoryPressurePolicy::new(800, 700, 2, 3, 61).unwrap();
    let step = |m: &mut MemoryPressure, second, level| {
        m.evaluate(
            &PressureSample {
                occupancy_permille: Some(level),
                used_bytes: u64::from(level),
                limit_bytes: Some(1000),
                at: t + Duration::from_secs(second),
            },
            &policy,
        )
    };
    let closed = |duration_seconds| {
        Some(PressureTransition::Closed {
            peak_bytes: 800,
            limit_bytes: 1000,
            peak_permille: 800,
            duration_seconds,
        })
    };
    let settling = || {
        let mut m = MemoryPressure::default();
        assert_eq!(step(&mut m, 0, 800), None);
        assert_eq!(
            step(&mut m, 1, 800),
            Some(PressureTransition::Opened {
                used_bytes: 800,
                limit_bytes: 1000,
                occupancy_permille: 800,
            })
        );
        for s in 2..=4 {
            assert_eq!(step(&mut m, s, 600), None);
        }
        m
    };
    let mut normal = settling();
    assert_eq!(step(&mut normal, 64, 750), None);
    assert_eq!(step(&mut normal, 65, 750), closed(64));
    let mut returning = settling();
    assert_eq!(step(&mut returning, 64, 800), None);
    assert_eq!(step(&mut returning, 65, 800), None);
    assert_eq!(returning.abandon(t + Duration::from_secs(66)), closed(65));
    assert_eq!(
        step(&mut settling(), u64::from(u32::MAX) + 3, 750),
        closed(1)
    );
}

#[test]
fn sample_clones_and_diagnostics() {
    let at = Instant::now();
    let m = cloned(&memory(at));
    assert_eq!(
        (m.occupancy_permille, m.used_bytes, m.limit_bytes, m.at),
        (Some(820), 82, Some(100), at)
    );
    assert_eq!(format!("{m:?}"), format!("PressureSample {{ occupancy_permille: Some(820), used_bytes: 82, limit_bytes: Some(100), at: {at:?} }}"));
    let c = cloned(&cpu(at));
    assert_eq!(
        (c.occupancy_permille, c.used_millis, c.limit_millis, c.at),
        (Some(900), 90, Some(100), at)
    );
    assert_eq!(format!("{c:?}"), format!("CpuPressureSample {{ occupancy_permille: Some(900), used_millis: 90, limit_millis: Some(100), at: {at:?} }}"));
}

#[test]
fn transition_equality_and_clones() {
    macro_rules! check {
        ($ty:ident, $used:ident, $limit:ident, $peak:ident, $opened:literal, $closed:literal) => {{
            let open = |used, limit, occupancy_permille| $ty::Opened {
                $used: used,
                $limit: limit,
                occupancy_permille,
            };
            let close = |peak, limit, peak_permille, duration_seconds| $ty::Closed {
                $peak: peak,
                $limit: limit,
                peak_permille,
                duration_seconds,
            };
            distinct(|| {
                [
                    open(82, 100, 820),
                    open(83, 100, 820),
                    open(82, 101, 820),
                    open(82, 100, 821),
                    close(92, 100, 920, 4),
                    close(93, 100, 920, 4),
                    close(92, 101, 920, 4),
                    close(92, 100, 921, 4),
                    close(92, 100, 920, 5),
                ]
            });
            for (edge, expected) in [
                (open(82, 100, 820), $opened),
                (close(92, 100, 920, 4), $closed),
            ] {
                assert_eq!(format!("{edge:?}"), expected);
                assert_eq!(cloned(&edge), edge);
            }
        }};
    }
    check!(
        PressureTransition,
        used_bytes,
        limit_bytes,
        peak_bytes,
        "Opened { used_bytes: 82, limit_bytes: 100, occupancy_permille: 820 }",
        "Closed { peak_bytes: 92, limit_bytes: 100, peak_permille: 920, duration_seconds: 4 }"
    );
    check!(
        CpuPressureTransition,
        used_millis,
        limit_millis,
        peak_millis,
        "Opened { used_millis: 82, limit_millis: 100, occupancy_permille: 820 }",
        "Closed { peak_millis: 92, limit_millis: 100, peak_permille: 920, duration_seconds: 4 }"
    );
    let edges = |millis, bytes| PressureEdges {
        cpu: Some(CpuPressureTransition::Opened {
            used_millis: millis,
            limit_millis: 100,
            occupancy_permille: 900,
        }),
        memory: Some(PressureTransition::Opened {
            used_bytes: bytes,
            limit_bytes: 100,
            occupancy_permille: 820,
        }),
    };
    distinct(|| [edges(90, 82), edges(91, 82), edges(90, 83)]);
    assert_eq!(
        format!("{:?}", edges(90, 82)),
        "PressureEdges { cpu: Some(Opened { used_millis: 90, limit_millis: 100, occupancy_permille: 900 }), memory: Some(Opened { used_bytes: 82, limit_bytes: 100, occupancy_permille: 820 }) }");
}

#[test]
fn open_pressure_diagnostics() {
    let mut monitor = PressureMonitor::default();
    let mut mem = MemoryPressure::default();
    let mut processor = CpuPressure::default();
    let p = MemoryPressurePolicy::new(800, 700, 2, 2, 60).unwrap();
    let at = Instant::now();
    for _ in 0..2 {
        monitor.evaluate(&cpu(at), &memory(at), &p, &p);
        mem.evaluate(&memory(at), &p);
        processor.evaluate(&cpu(at), &p);
    }
    let phase = |peak, level| {
        format!(
            "Open {{ opened_at: {at:?}, limit: 100, peak_permille: {level}, peak: {peak}, \
             below: 0, returning: 0, settling_since: None }}"
        )
    };
    let m = format!("MemoryPressure {{ phase: {} }}", phase(82, 820));
    let c = format!("CpuPressure {{ phase: {} }}", phase(90, 900));
    assert_eq!(format!("{mem:?}"), m);
    assert_eq!(format!("{processor:?}"), c);
    assert_eq!(
        format!("{monitor:?}"),
        format!("PressureMonitor {{ cpu: {c}, memory: {m} }}")
    );
}
