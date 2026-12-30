use std::time::{Duration, UNIX_EPOCH};

use metrics_exporter_prometheus::PrometheusBuilder;

use super::{sample_with_clock, timestamp_at};

mod recorder;

use recorder::{Observation, SampleRecorder};

#[test]
fn supplied_timestamps_preserve_epoch_and_fractional_seconds() {
    for (time, expected) in [
        (UNIX_EPOCH - Duration::new(7, 250_000_000), 0.0_f64),
        (UNIX_EPOCH - Duration::from_nanos(100), 0.0),
        (UNIX_EPOCH, 0.0),
        (UNIX_EPOCH + Duration::from_nanos(100), 0.000_000_1),
        (UNIX_EPOCH + Duration::new(18, 125_000_000), 18.125),
        (UNIX_EPOCH + Duration::new(18, 999_999_900), 18.999_999_9),
        (UNIX_EPOCH + Duration::new(19, 0), 19.0),
        (
            UNIX_EPOCH + Duration::new(1_700_000_000, 125_000_000),
            1_700_000_000.125,
        ),
    ] {
        assert_eq!(timestamp_at(time).to_bits(), expected.to_bits());
    }
}

#[test]
fn sampling_registers_before_reading_and_sets_the_result_even_when_time_goes_back() {
    use Observation::{Registered, Set};

    let recorder = SampleRecorder::default();
    metrics::with_local_recorder(&recorder, || {
        for (time, expected) in [
            (UNIX_EPOCH + Duration::new(18, 125_000_000), 18.125),
            (UNIX_EPOCH + Duration::new(7, 500_000_000), 7.5),
            (UNIX_EPOCH - Duration::from_nanos(100), 0.0),
        ] {
            let before = recorder.0.lock().unwrap().len();
            sample_with_clock(|| {
                assert_eq!(recorder.0.lock().unwrap()[before..], [Registered]);
                time
            });
            assert_eq!(
                recorder.0.lock().unwrap()[before..],
                [Registered, Set(expected)]
            );
        }
    });
}

#[test]
fn sampled_gauge_renders_seconds_without_changing_on_scrape() {
    let recorder = PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    metrics::with_local_recorder(&recorder, || {
        let metric = "cma_telemetry_sample_timestamp_seconds";
        for (time, line) in [
            (
                UNIX_EPOCH + Duration::new(18, 125_000_000),
                "cma_telemetry_sample_timestamp_seconds 18.125",
            ),
            (
                UNIX_EPOCH - Duration::from_nanos(100),
                "cma_telemetry_sample_timestamp_seconds 0",
            ),
        ] {
            sample_with_clock(|| time);
            for _ in 0..2 {
                let rendered = handle.render();
                let mut series = rendered.lines().filter(|value| value.starts_with(metric));
                assert_eq!(series.next(), Some(line));
                assert_eq!(series.next(), None);
            }
        }
    });
}
