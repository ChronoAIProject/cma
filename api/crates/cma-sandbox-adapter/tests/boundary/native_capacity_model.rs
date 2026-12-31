use cma_runtime_wire::runtime_failure::capacity::{
    RuntimeCapacityKind, RuntimeCapacityReason, RuntimeWorkloadClass,
};
use cma_sandbox_adapter::capacity_model::{
    native_http_sessions, RuntimeCapacityConfig, RuntimeWorkloadScope,
};
use std::time::Duration;

#[test]
fn capacity_configuration_keeps_first_error_and_limits() {
    let default = RuntimeCapacityConfig::default();
    let bad = [
        (
            RuntimeCapacityConfig {
                stream_limit: 0,
                request_limit: 0,
                ..default
            },
            "runtime stream limit must be 1..4096",
        ),
        (
            RuntimeCapacityConfig {
                stream_reserve: 64,
                request_limit: 0,
                ..default
            },
            "runtime stream reserve must be less than its limit",
        ),
        (
            RuntimeCapacityConfig {
                request_limit: 4097,
                ..default
            },
            "runtime request limit must be 1..4096",
        ),
        (
            RuntimeCapacityConfig {
                request_reserve: 32,
                ..default
            },
            "runtime request reserve must be less than its limit",
        ),
        (
            RuntimeCapacityConfig {
                native_http_session_limit: 15,
                ..default
            },
            "runtime native HTTP session limit must be 16..128",
        ),
        (
            RuntimeCapacityConfig {
                native_http_session_reserve: 16,
                ..default
            },
            "runtime native HTTP session reserve must be 0..15",
        ),
        (
            RuntimeCapacityConfig {
                request_queue_limit: 1025,
                ..default
            },
            "runtime request queue limit must be 0..1024",
        ),
        (
            RuntimeCapacityConfig {
                request_queue_max_wait: Duration::from_nanos(999_999),
                ..default
            },
            "runtime request queue wait must be 1..60000 milliseconds",
        ),
    ];
    for (config, reason) in bad {
        assert_eq!(config.validate().unwrap_err(), reason);
    }
    let boundary = RuntimeCapacityConfig {
        stream_limit: 4096,
        stream_reserve: 4095,
        request_limit: 1,
        request_reserve: 0,
        native_http_session_limit: 128,
        native_http_session_reserve: 15,
        request_queue_limit: 1024,
        request_queue_max_wait: Duration::from_secs(60),
    };
    assert_eq!(boundary.validate().unwrap(), boundary);
}

#[test]
fn capacity_headroom_keeps_one_ordinary_slot() {
    let default = RuntimeCapacityConfig::default();
    assert_eq!(default.usable_streams(), 64);
    assert_eq!(default.usable_requests(), 24);
    let invalid = RuntimeCapacityConfig {
        stream_limit: 4,
        stream_reserve: 5,
        ..default
    };
    assert_eq!(invalid.usable_streams(), 0);
    assert_eq!(
        RuntimeCapacityConfig::effective_session_reserve(usize::MAX),
        15
    );
    assert_eq!(RuntimeCapacityConfig::effective_session_reserve(0), 4);
    assert_eq!(RuntimeCapacityConfig::default_request_reserve_for(1), 0);
    assert_eq!(RuntimeCapacityConfig::default_request_reserve_for(2), 1);
    assert_eq!(RuntimeCapacityConfig::default_request_reserve_for(32), 8);
    let small = RuntimeCapacityConfig {
        request_limit: 3,
        request_reserve: 99,
        ..default
    };
    assert_eq!(small.unpooled_request_reserve(), 2);
}

#[test]
fn capacity_fleet_count_keeps_one_spare() {
    let default = RuntimeCapacityConfig::default();
    assert_eq!(default.required_ready_instances(0, 0).unwrap(), 1);
    assert_eq!(default.required_ready_instances(64, 49).unwrap(), 4);
    assert_eq!(default.required_ready_instances(65, 24).unwrap(), 3);
    let single = RuntimeCapacityConfig {
        stream_limit: 1,
        ..default
    };
    assert_eq!(
        single.required_ready_instances(usize::MAX, 0).unwrap_err(),
        "runtime capacity arithmetic overflow"
    );
}

#[tokio::test]
async fn capacity_task_scope_inherits_only_into_ordinary_calls() {
    use RuntimeWorkloadClass::*;
    assert_eq!(Ordinary.effective(), Ordinary);
    Continuity
        .scope(async {
            assert_eq!(Ordinary.effective(), Continuity);
            assert_eq!(Control.effective(), Control);
            Ordinary
                .scope(async {
                    assert_eq!(Ordinary.effective(), Continuity);
                    Control
                        .scope(async {
                            assert_eq!(Ordinary.effective(), Control);
                        })
                        .await;
                    assert_eq!(Ordinary.effective(), Continuity);
                })
                .await;
        })
        .await;
    assert_eq!(Ordinary.effective(), Ordinary);
}

#[test]
fn capacity_http_refusal_preserves_original_workload() {
    for class in [
        RuntimeWorkloadClass::Ordinary,
        RuntimeWorkloadClass::Continuity,
        RuntimeWorkloadClass::Control,
    ] {
        let refusal = native_http_sessions(class);
        assert_eq!(refusal.kind, RuntimeCapacityKind::Request);
        assert_eq!(refusal.class, class);
        assert_eq!(refusal.reason, RuntimeCapacityReason::NativeHttpSessions);
        assert_eq!(
            refusal.to_string(),
            "runtime_request_capacity_exhausted: native_http_sessions"
        );
    }
}
