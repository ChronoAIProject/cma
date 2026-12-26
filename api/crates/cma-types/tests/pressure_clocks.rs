use cma_types::{
    CpuPressureSample, CpuPressureTransition, MemoryPressurePolicy, PressureEdges, PressureMonitor,
    PressureSample, PressureTransition,
};
use std::time::{Duration, Instant};

#[test]
fn monitor_keeps_sample_clocks_independent() {
    let t = Instant::now();
    let policy = MemoryPressurePolicy::new(800, 700, 2, 3, 61).unwrap();
    let read = |monitor: &mut PressureMonitor, cpu_ms, memory_ms, level| {
        monitor.evaluate(
            &CpuPressureSample {
                at: t + Duration::from_millis(cpu_ms),
                occupancy_permille: Some(level),
                used_millis: 91,
                limit_millis: Some(113),
            },
            &PressureSample {
                at: t + Duration::from_millis(memory_ms),
                occupancy_permille: Some(level),
                used_bytes: 83,
                limit_bytes: Some(101),
            },
            &policy,
            &policy,
        )
    };
    let mut monitor = PressureMonitor::default();
    let none = PressureEdges::default();
    assert_eq!(read(&mut monitor, 0, 500, 850), none);
    assert_eq!(
        read(&mut monitor, 1_750, 4_125, 850),
        PressureEdges {
            cpu: Some(CpuPressureTransition::Opened {
                used_millis: 91,
                limit_millis: 113,
                occupancy_permille: 850,
            }),
            memory: Some(PressureTransition::Opened {
                used_bytes: 83,
                limit_bytes: 101,
                occupancy_permille: 850,
            }),
        }
    );
    for (cpu, memory) in [(2_000, 5_000), (3_000, 6_000), (4_500, 9_250)] {
        assert_eq!(read(&mut monitor, cpu, memory, 650), none);
    }
    // Both just short of 61 seconds, then exactly at their own floors.
    assert_eq!(read(&mut monitor, 65_499, 70_249, 700), none);
    assert_eq!(
        read(&mut monitor, 65_500, 70_250, 700),
        PressureEdges {
            cpu: Some(CpuPressureTransition::Closed {
                peak_millis: 91,
                limit_millis: 113,
                peak_permille: 850,
                duration_seconds: 63,
            }),
            memory: Some(PressureTransition::Closed {
                peak_bytes: 83,
                limit_bytes: 101,
                peak_permille: 850,
                duration_seconds: 66,
            }),
        }
    );
    assert_eq!(monitor.abandon(t + Duration::from_secs(71)), none);
}
