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
