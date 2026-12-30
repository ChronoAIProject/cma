use crate::{error, rejects, wire};
use cma_types::*;
use std::time::{Duration, Instant};

fn form((a, b, c, d, e): (u16, u16, u16, u16, u32)) -> String {
    format!(
        r#"{{"enter_permille":{a},"exit_permille":{b},"enter_samples":{c},"exit_samples":{d},"settle_seconds":{e}}}"#
    )
}

#[test]
fn pressure_rules_in_order() {
    use InvalidPressurePolicy::*;
    for (fields, err, debug, message) in [
        (
            (0, 100, 0, 0, 0),
            ThresholdOutOfRange { got: 0 },
            "ThresholdOutOfRange { got: 0 }",
            "the entry threshold must be between 1 and 1000 permille, got 0",
        ),
        (
            (1001, 0, 0, 0, 0),
            ThresholdOutOfRange { got: 1001 },
            "ThresholdOutOfRange { got: 1001 }",
            "the entry threshold must be between 1 and 1000 permille, got 1001",
        ),
        (
            (65535, 0, 2, 2, 60),
            ThresholdOutOfRange { got: 65535 },
            "ThresholdOutOfRange { got: 65535 }",
            "the entry threshold must be between 1 and 1000 permille, got 65535",
        ),
        (
            (1, 0, 0, 0, 0),
            BandTooNarrow {
                enter: 1,
                exit: 0,
                width: 1,
                min: 50,
            },
            "BandTooNarrow { enter: 1, exit: 0, width: 1, min: 50 }",
            "the hysteresis band must be at least 50 permille wide; 1 over 0 is 1",
        ),
        (
            (99, 50, 1, 0, 0),
            BandTooNarrow {
                enter: 99,
                exit: 50,
                width: 49,
                min: 50,
            },
            "BandTooNarrow { enter: 99, exit: 50, width: 49, min: 50 }",
            "the hysteresis band must be at least 50 permille wide; 99 over 50 is 49",
        ),
        (
            (900, 65535, 2, 2, 60),
            BandTooNarrow {
                enter: 900,
                exit: 65535,
                width: 0,
                min: 50,
            },
            "BandTooNarrow { enter: 900, exit: 65535, width: 0, min: 50 }",
            "the hysteresis band must be at least 50 permille wide; 900 over 65535 is 0",
        ),
        (
            (50, 0, 0, 0, 0),
            EntryIsACrossing { got: 0 },
            "EntryIsACrossing { got: 0 }",
            "entering takes at least 2 consecutive samples, got 0",
        ),
        (
            (50, 0, 1, 0, 0),
            EntryIsACrossing { got: 1 },
            "EntryIsACrossing { got: 1 }",
            "entering takes at least 2 consecutive samples, got 1",
        ),
        (
            (100, 50, 2, 1, 0),
            LeavingIsEasierThanEntering { enter: 2, exit: 1 },
            "LeavingIsEasierThanEntering { enter: 2, exit: 1 }",
            "leaving must take at least as many samples as entering; 1 against 2",
        ),
        (
            (1000, 950, 2, 2, 59),
            SettleTooShort { got: 59, min: 60 },
            "SettleTooShort { got: 59, min: 60 }",
            "the settle floor must be at least 60s, got 59s",
        ),
        (
            (1000, 950, 2, 2, 0),
            SettleTooShort { got: 0, min: 60 },
            "SettleTooShort { got: 0, min: 60 }",
            "the settle floor must be at least 60s, got 0s",
        ),
    ] {
        let (a, b, c, d, e) = fields;
        assert_eq!(MemoryPressurePolicy::new(a, b, c, d, e), Err(err));
        error(err, message, debug);
        let wrapped = CoreError::from(err);
        assert_eq!(wrapped, CoreError::InvalidPressurePolicy(err));
        assert_eq!(
            format!("{wrapped:?}"),
            format!("InvalidPressurePolicy({debug})")
        );
        assert_eq!(wrapped.code(), "invalid_pressure_policy");
        assert_eq!(
            wrapped.to_string(),
            format!("invalid pressure policy: {message}")
        );
        assert_eq!(
            std::error::Error::source(&wrapped).unwrap().to_string(),
            message
        );
        assert_eq!(
            serde_json::from_str::<CpuPressurePolicy>(&form(fields))
                .unwrap_err()
                .to_string(),
            message
        );
    }
}

fn policy() -> MemoryPressurePolicy {
    MemoryPressurePolicy::new(800, 700, 2, 2, 60).unwrap()
}

#[test]
fn validated_policy_forms() {
    let defaults = MemoryPressurePolicy::default();
    assert_eq!(CpuPressurePolicy::default(), defaults);
    assert_eq!(
        defaults,
        MemoryPressurePolicy::new(800, 700, 5, 15, 120).unwrap()
    );
    for fields in [
        (50, 0, 2, 2, 60),
        (52, 1, 3, 4, 61),
        (800, 700, 5, 15, 120),
        (999, 949, 2, 3, 60),
        (1000, 950, u16::MAX, u16::MAX, u32::MAX),
    ] {
        let (a, b, c, d, e) = fields;
        let p = CpuPressurePolicy::new(a, b, c, d, e).unwrap();
        assert_eq!(
            (
                p.enter_permille(),
                p.exit_permille(),
                p.enter_samples(),
                p.exit_samples(),
                p.settle_seconds()
            ),
            fields
        );
        let json = form(fields);
        wire(&p, &json);
        let extra = json.replacen('{', r#"{"future":true,"#, 1);
        assert_eq!(
            serde_json::from_str::<MemoryPressurePolicy>(&extra).unwrap(),
            p
        );
    }
    let ok = form((800, 700, 5, 15, 120));
    rejects::<MemoryPressurePolicy>(&[
        "{}",
        &ok.replace("800", "65536"),
        &ok.replace("700", "-1"),
        &ok.replace("120", "4294967296"),
        &ok.replace("120", "null"),
        &ok.replacen('{', r#"{"enter_samples":3,"#, 1),
    ]);
}

fn sample(at: Instant, value: u16) -> PressureSample {
    PressureSample {
        at,
        occupancy_permille: Some(value),
        limit_bytes: Some(100),
        used_bytes: u64::from(value),
    }
}

fn cpu(at: Instant, value: u16) -> CpuPressureSample {
    CpuPressureSample {
        at,
        occupancy_permille: Some(value),
        limit_millis: Some(250),
        used_millis: u32::from(value),
    }
}

fn opened() -> PressureTransition {
    PressureTransition::Opened {
        used_bytes: 800,
        limit_bytes: 100,
        occupancy_permille: 800,
    }
}
fn closed(seconds: u32) -> PressureTransition {
    PressureTransition::Closed {
        peak_bytes: 800,
        limit_bytes: 100,
        peak_permille: 800,
        duration_seconds: seconds,
    }
}
fn secs(t: u64) -> Duration {
    Duration::from_secs(t)
}

#[test]
fn timestamp_selection_and_return() {
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    let p = policy();
    let mut monitor = PressureMonitor::default();
    let mut read = |cpu_ms, memory_ms, level| {
        monitor.evaluate(
            &cpu(at(cpu_ms), level),
            &sample(at(memory_ms), level),
            &p,
            &p,
        )
    };
    let silent = PressureEdges::default();
    assert_eq!(read(100, 500, 800), silent);
    assert_eq!(
        read(1_999, 3_125, 800),
        PressureEdges {
            cpu: Some(CpuPressureTransition::Opened {
                used_millis: 800,
                limit_millis: 250,
                occupancy_permille: 800,
            }),
            memory: Some(opened()),
        }
    );
    // The second low reading starts each floor. A backwards reading keeps it.
    assert_eq!(read(2_250, 4_000, 699), silent);
    assert_eq!(read(4_250, 6_875, 699), silent);
    assert_eq!(read(3_000, 5_125, 700), silent);
    assert_eq!(read(64_249, 66_874, 800), silent);
    // The second high reading cancels both timers exactly at their deadlines.
    assert_eq!(read(64_250, 66_875, 800), silent);
    assert_eq!(read(68_000, 69_000, 699), silent);
    assert_eq!(read(70_125, 72_125, 699), silent);
    assert_eq!(read(130_124, 132_124, 700), silent);
    assert_eq!(
        read(130_125, 132_125, 700),
        PressureEdges {
            cpu: Some(CpuPressureTransition::Closed {
                peak_millis: 800,
                limit_millis: 250,
                peak_permille: 800,
                duration_seconds: 128,
            }),
            memory: Some(closed(129)),
        }
    );
    assert_eq!(monitor.abandon(at(140_000)), silent);
}

#[test]
fn timestamp_abandon_and_reopen() {
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    let p = policy();
    let mut memory = MemoryPressure::default();
    let mut processor = CpuPressure::default();
    assert_eq!(memory.evaluate(&sample(at(100), 800), &p), None);
    assert_eq!(processor.evaluate(&cpu(at(125), 800), &p), None);
    assert_eq!(memory.evaluate(&sample(at(1_900), 800), &p), Some(opened()));
    assert_eq!(
        processor.evaluate(&cpu(at(2_875), 800), &p),
        Some(CpuPressureTransition::Opened {
            used_millis: 800,
            limit_millis: 250,
            occupancy_permille: 800,
        })
    );
    assert_eq!(memory.evaluate(&sample(at(3_100), 699), &p), None);
    assert_eq!(memory.evaluate(&sample(at(4_875), 699), &p), None);
    let gap = PressureSample {
        limit_bytes: None,
        ..sample(at(5_001), 900)
    };
    assert_eq!(memory.evaluate(&gap, &p), None);
    assert_eq!(
        format!("{memory:?}"),
        format!(
            "MemoryPressure {{ phase: Open {{ opened_at: {:?}, limit: 100, peak_permille: 800, \
             peak: 800, below: 2, returning: 0, settling_since: Some({:?}) }} }}",
            at(1_900),
            at(4_875)
        )
    );
    assert_eq!(memory.abandon(at(1_899)), Some(closed(0)));
    assert_eq!(memory.abandon(at(6_000)), None);
    assert_eq!(memory.evaluate(&sample(at(6_125), 800), &p), None);
    assert_eq!(memory.evaluate(&sample(at(7_875), 800), &p), Some(opened()));
    assert_eq!(
        format!("{memory:?}"),
        format!(
            "MemoryPressure {{ phase: Open {{ opened_at: {:?}, limit: 100, peak_permille: 800, \
             peak: 800, below: 0, returning: 0, settling_since: None }} }}",
            at(7_875)
        )
    );
    // Subtract first. The two readings straddle a whole second by only 250 ms.
    assert_eq!(memory.abandon(at(8_125)), Some(closed(0)));
    assert_eq!(processor.evaluate(&cpu(at(4_125), 699), &p), None);
    assert_eq!(processor.evaluate(&cpu(at(5_500), 699), &p), None);
    assert_eq!(processor.evaluate(&cpu(at(1_999), 700), &p), None);
    assert_eq!(
        format!("{processor:?}"),
        format!(
            "CpuPressure {{ phase: Open {{ opened_at: {:?}, limit: 250, peak_permille: 800, \
             peak: 800, below: 0, returning: 0, settling_since: Some({:?}) }} }}",
            at(2_875),
            at(5_500)
        )
    );
    assert_eq!(
        processor.abandon(at(6_874)),
        Some(CpuPressureTransition::Closed {
            peak_millis: 800,
            limit_millis: 250,
            peak_permille: 800,
            duration_seconds: 3,
        })
    );
    assert_eq!(processor.abandon(at(7_000)), None);
}

#[test]
fn thresholds_gaps_peaks_and_settle() {
    let t = Instant::now();
    let mut fold = MemoryPressure::default();
    let p = policy();
    let read = |f: &mut MemoryPressure, n, v| f.evaluate(&sample(t + secs(n), v), &p);
    assert_eq!(fold.abandon(t), None);
    assert_eq!(read(&mut fold, 0, 800), None);
    assert_eq!(read(&mut fold, 1, 799), None);
    assert_eq!(read(&mut fold, 2, 1000), None);
    let no_limit = PressureSample {
        limit_bytes: None,
        ..sample(t, 0)
    };
    let no_value = PressureSample {
        occupancy_permille: None,
        ..sample(t, 0)
    };
    assert_eq!(fold.evaluate(&no_limit, &p), None);
    assert_eq!(fold.evaluate(&no_value, &p), None);
    assert_eq!(read(&mut fold, 3, 800), Some(opened()));
    assert_eq!(read(&mut fold, 4, 699), None);
    assert_eq!(read(&mut fold, 5, 700), None);
    assert_eq!(read(&mut fold, 6, 699), None);
    assert!(format!("{fold:?}").contains("settling_since: None"));
    let changed = PressureSample {
        used_bytes: u64::MAX,
        limit_bytes: Some(1),
        ..sample(t + secs(7), 750)
    };
    assert_eq!(fold.evaluate(&changed.clone(), &p), None);
    assert_eq!(read(&mut fold, 8, u16::MAX), None);
    assert_eq!(read(&mut fold, 9, 0), None);
    assert_eq!(read(&mut fold, 10, 699), None);
    assert_eq!(read(&mut fold, 11, 699), None);
    assert!(format!("{fold:?}").contains("below: 3, returning: 0, settling_since: Some"));
    let ns = Duration::from_nanos(1);
    assert_eq!(fold.evaluate(&sample(t + secs(70) - ns, 710), &p), None);
    assert_eq!(
        fold.evaluate(
            &PressureSample {
                at: t + secs(70),
                ..no_limit
            },
            &p
        ),
        None
    );
    assert_eq!(
        fold.evaluate(
            &PressureSample {
                at: t + secs(70),
                ..no_value
            },
            &p
        ),
        None
    );
    assert_eq!(
        read(&mut fold, 70, 800),
        Some(PressureTransition::Closed {
            peak_bytes: u64::MAX,
            limit_bytes: 100,
            peak_permille: u16::MAX,
            duration_seconds: 67
        })
    );
    assert_eq!(fold.abandon(t), None);
    assert_eq!(read(&mut fold, 71, 800), None);
    assert_eq!(read(&mut fold, 72, 800), Some(opened()));
}

#[test]
fn returning_dwell_preempts_close() {
    let t = Instant::now();
    let mut m = MemoryPressure::default();
    for (n, v) in [
        (0, 800),
        (1, 800),
        (2, 699),
        (3, 699),
        (4, 800),
        (5, 799),
        (6, 800),
        (63, 800),
        (64, 800),
        (65, 699),
        (66, 699),
        (125, 700),
        (126, 700),
    ] {
        let expected = match n {
            1 => Some(opened()),
            126 => Some(closed(125)),
            _ => None,
        };
        assert_eq!(
            m.evaluate(&sample(t + secs(n), v), &policy()),
            expected,
            "{n}"
        );
        if n == 63 {
            assert!(format!("{m:?}").contains("below: 0, returning: 0, settling_since: None"));
        }
    }
    assert_eq!(
        format!("{m:?}"),
        "MemoryPressure { phase: Quiet { above: 0 } }"
    );
}

#[test]
fn maximum_dwell_and_abandon() {
    let t = Instant::now();
    let p = CpuPressurePolicy::new(1000, 950, u16::MAX, u16::MAX, u32::MAX).unwrap();
    let mut m = MemoryPressure::default();
    assert_eq!(m.evaluate(&sample(t, 800), &policy()), None);
    assert_eq!(m.abandon(t), None);
    for _ in 1..u16::MAX {
        assert_eq!(m.evaluate(&sample(t, 1000), &p), None);
    }
    assert_eq!(
        m.evaluate(&sample(t, 1000), &p),
        Some(PressureTransition::Opened {
            used_bytes: 1000,
            limit_bytes: 100,
            occupancy_permille: 1000
        })
    );
    for _ in 0..=u16::MAX {
        assert_eq!(m.evaluate(&sample(t, 1), &p), None);
    }
    assert!(format!("{m:?}").contains("below: 65535"));
    assert_eq!(
        m.abandon(t + secs(u64::from(u32::MAX) + 2)),
        Some(PressureTransition::Closed {
            peak_bytes: 1000,
            limit_bytes: 100,
            peak_permille: 1000,
            duration_seconds: 1
        })
    );
    assert_eq!(m.abandon(t), None);
    for delta in [
        Duration::ZERO,
        Duration::from_millis(1999),
        secs(u64::from(u32::MAX)),
    ] {
        assert_eq!(m.evaluate(&sample(t, 800), &policy()), None);
        assert_eq!(m.evaluate(&sample(t, 800), &policy()), Some(opened()));
        assert_eq!(m.abandon(t + delta), Some(closed(delta.as_secs() as u32)));
    }
    let mut c = CpuPressure::default();
    assert!(c.abandon(t).is_none());
    let high = CpuPressureSample {
        limit_millis: Some(u32::MAX),
        used_millis: u32::MAX,
        ..cpu(t, u16::MAX)
    };
    assert!(c.evaluate(&high.clone(), &policy()).is_none());
    assert_eq!(
        c.evaluate(&high, &policy()),
        Some(CpuPressureTransition::Opened {
            used_millis: u32::MAX,
            limit_millis: u32::MAX,
            occupancy_permille: u16::MAX
        })
    );
    assert_eq!(
        c.abandon(t - secs(1)),
        Some(CpuPressureTransition::Closed {
            peak_millis: u32::MAX,
            limit_millis: u32::MAX,
            peak_permille: u16::MAX,
            duration_seconds: 0
        })
    );
    assert!(c.abandon(t).is_none());
}

#[test]
fn monitor_tracks_both_resources_independently() {
    let t = Instant::now();
    let mut monitor = PressureMonitor::default();
    let slow = MemoryPressurePolicy::new(800, 700, 3, 3, 60).unwrap();
    let cpu_open = CpuPressureTransition::Opened {
        used_millis: 900,
        limit_millis: 250,
        occupancy_permille: 900,
    };
    let cpu_closed = |s| CpuPressureTransition::Closed {
        peak_millis: 900,
        limit_millis: 250,
        peak_permille: 900,
        duration_seconds: s,
    };
    let none = PressureEdges::default();
    assert_eq!(
        none,
        PressureEdges {
            cpu: None,
            memory: None
        }
    );
    assert_eq!(monitor.abandon(t), none);
    for n in 0..=5 {
        let at = t + secs(n);
        let edge = monitor.evaluate(
            &cpu(at, if n < 2 { 900 } else { 0 }),
            &sample(at, if n < 3 { 800 } else { 0 }),
            &policy(),
            &slow,
        );
        assert_eq!(edge.cpu, (n == 1).then(|| cpu_open.clone()));
        assert_eq!(edge.memory, (n == 2).then(opened));
    }
    let at = t + secs(63);
    assert_eq!(
        monitor.evaluate(&cpu(at, 0), &sample(at, 0), &policy(), &slow),
        PressureEdges {
            cpu: Some(cpu_closed(62)),
            memory: None
        }
    );
    assert_eq!(
        monitor.abandon(at),
        PressureEdges {
            cpu: None,
            memory: Some(closed(61))
        }
    );
    for i in 0..2 {
        let result = monitor.evaluate(&cpu(at, 900), &sample(at, 800), &policy(), &policy());
        assert_eq!(result.cpu, (i == 1).then(|| cpu_open.clone()));
        assert_eq!(result.memory, (i == 1).then(opened));
    }
    assert_eq!(
        monitor.abandon(at + secs(4)),
        PressureEdges {
            cpu: Some(cpu_closed(4)),
            memory: Some(closed(4))
        }
    );
    assert_eq!(monitor.abandon(at), none);
}
