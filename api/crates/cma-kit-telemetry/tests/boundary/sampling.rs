use cma_kit_telemetry::sample;

#[path = "../../src/sampling_tests/recorder.rs"]
mod recorder;

use recorder::{Observation, SampleRecorder};

#[test]
fn sample_registers_and_sets_once_on_each_active_recorder() {
    let outer = SampleRecorder::default();
    let inner = SampleRecorder::default();
    metrics::with_local_recorder(&outer, || {
        sample();
        assert_samples(&outer, 1);
        assert_samples(&inner, 0);
        metrics::with_local_recorder(&inner, sample);
        assert_samples(&outer, 1);
        assert_samples(&inner, 1);
        sample();
    });
    assert_samples(&outer, 2);
    assert_samples(&inner, 1);
}

fn assert_samples(recorder: &SampleRecorder, count: usize) {
    use Observation::{Registered, Set};

    let events = recorder.0.lock().unwrap();
    assert_eq!(events.len(), 2 * count);
    for pair in events.chunks_exact(2) {
        assert!(
            matches!(pair, [Registered, Set(value)] if value.is_finite() && !value.is_sign_negative())
        );
    }
}
