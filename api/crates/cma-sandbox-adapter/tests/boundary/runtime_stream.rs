use cma_sandbox_adapter::{
    capacity::{
        RuntimeCapacityAuthority, RuntimeCapacityConfig, RuntimePermitKind, RuntimeWorkloadClass,
    },
    model_pod_binding::PodBinding,
    runtime_stream::{admit_stream, open_verified_stream, RuntimeStreamAdmission},
    runtime_stream_policy::{
        runtime_stream_eof, runtime_stream_refuses_io, runtime_stream_remaining,
        runtime_stream_terminal, runtime_stream_upgrade_refusal, StreamUpgradeRefusal,
    },
};
use std::{cell::RefCell, time::Duration};
use tokio::time::{sleep, Instant};

fn binding() -> PodBinding {
    PodBinding {
        sandbox_name: "member".into(),
        sandbox_uid: "member-uid".into(),
        pod_name: "member".into(),
        pod_uid: "pod-uid".into(),
        pod_ip: "192.0.2.3".parse().unwrap(),
        runtime_generation: Some(4),
        runtime_container_id: Some("container".into()),
        runtime_restart_count: Some(0),
    }
}

#[test]
fn stream_admission_and_refusal_keep_original_classes() {
    let authority = RuntimeCapacityAuthority::new(RuntimeCapacityConfig {
        stream_limit: 3,
        request_limit: 2,
        stream_reserve: 1,
        request_reserve: 1,
        ..Default::default()
    })
    .unwrap();
    let (streams, requests) = (
        authority.available_streams(),
        authority.available_requests(),
    );
    let admit_request = || {
        #[cfg(feature = "test-support")]
        {
            use cma_sandbox_adapter::runtime_stream::REQUEST_STREAM_ADMISSION;
            admit_stream(&authority, REQUEST_STREAM_ADMISSION)
        }
        #[cfg(not(feature = "test-support"))]
        {
            use cma_sandbox_adapter::runtime_stream_policy::{
                runtime_stream_admission, RuntimeStreamKind,
            };
            let (kind, class) = runtime_stream_admission(RuntimeStreamKind::Request);
            authority.try_acquire(kind, class)
        }
    };
    let request = admit_request().unwrap();
    assert!(request.proves_request(&authority));
    assert_eq!(authority.available_requests(), requests - 1);
    let reserved = admit_request().err().unwrap();
    assert_eq!(reserved.kind, RuntimePermitKind::Request);
    assert_eq!(reserved.class, RuntimeWorkloadClass::Ordinary);
    assert_eq!(authority.available_streams(), streams);
    let conversation = admit_stream(&authority, RuntimeStreamAdmission::CONVERSATION).unwrap();
    let desktop = admit_stream(&authority, RuntimeStreamAdmission::DESKTOP).unwrap();
    assert_eq!(authority.available_streams(), streams - 2);
    assert!(!conversation.proves_request(&authority));
    assert!(admit_stream(&authority, RuntimeStreamAdmission::CONVERSATION).is_err());
    let continuity = admit_stream(&authority, RuntimeStreamAdmission::CONTINUITY_CONVERSATION).unwrap();
    assert_eq!(authority.available_streams(), streams - 3);
    drop((request, conversation, desktop, continuity));
    assert_eq!(authority.available_streams(), streams);
    assert_eq!(authority.available_requests(), requests);
    for code in 100..=599 {
        let expected = match code {
            429 => "capacity",
            400 | 401 | 403 | 405 | 422 => "rejected",
            _ => "unavailable",
        };
        let observed = match runtime_stream_upgrade_refusal(code) {
            StreamUpgradeRefusal::Capacity => "capacity",
            StreamUpgradeRefusal::Rejected => "rejected",
            StreamUpgradeRefusal::Unavailable => "unavailable",
        };
        assert_eq!(observed, expected);
    }
}

#[test]
fn stream_terminal_and_eof_keep_buffered_reads() {
    assert_eq!(
        runtime_stream_terminal(false, false, Some(true)),
        (true, false)
    );
    assert_eq!(
        runtime_stream_terminal(false, false, Some(false)),
        (true, true)
    );
    assert_eq!(runtime_stream_terminal(true, true, None), (true, true));
    assert!(!runtime_stream_refuses_io(true, false, false));
    assert!(runtime_stream_refuses_io(true, false, true));
    assert!(runtime_stream_refuses_io(false, true, false));
    assert!(runtime_stream_eof(true, 2, 2, 1));
    assert!(!runtime_stream_eof(true, 2, 2, 0));
    assert!(!runtime_stream_eof(true, 2, 3, 1));
    assert!(!runtime_stream_eof(false, 2, 2, 1));
}

#[tokio::test(start_paused = true)]
async fn open_checks_the_actual_pod_on_both_sides_of_authorization() {
    let expected = binding();
    for (
        changed_before,
        changed_after,
        authorization_error,
        second_call_delay,
        expected_result,
        steps,
    ) in [
        (
            true,
            false,
            false,
            0,
            Err("Sandbox Pod changed before runtime stream opened"),
            &["read"][..],
        ),
        (
            false,
            true,
            false,
            0,
            Err("Sandbox Pod changed while runtime stream opened"),
            &["read", "open", "authorize", "read"][..],
        ),
        (
            false,
            false,
            true,
            0,
            Err("owner refused"),
            &["read", "open", "authorize"][..],
        ),
        (
            false,
            false,
            false,
            1,
            Ok("stream"),
            &["read", "open", "authorize", "read"][..],
        ),
        (
            false,
            false,
            false,
            3,
            Err("deadline"),
            &["read", "open", "authorize", "read"][..],
        ),
    ] {
        let start = Instant::now();
        let calls = RefCell::new(Vec::new());
        let result = open_verified_stream(
            &expected,
            || {
                let after_open = !calls.borrow().is_empty();
                calls.borrow_mut().push("read");
                let mut observed = expected.clone();
                if if after_open {
                    changed_after
                } else {
                    changed_before
                } {
                    observed.pod_uid = "different-pod".into();
                }
                async move {
                    if after_open {
                        sleep(Duration::from_secs(second_call_delay)).await;
                    }
                    Ok(observed)
                }
            },
            |deadline| {
                calls.borrow_mut().push("open");
                async move {
                    assert_eq!(deadline, start + Duration::from_secs(10));
                    sleep(Duration::from_secs(8)).await;
                    Ok("stream")
                }
            },
            async {
                calls.borrow_mut().push("authorize");
                sleep(Duration::from_secs(20)).await;
                if authorization_error {
                    Err("owner refused")
                } else {
                    Ok(())
                }
            },
            |detail| match detail {
                "Sandbox Pod changed before runtime stream opened" => {
                    "Sandbox Pod changed before runtime stream opened"
                }
                "Sandbox Pod changed while runtime stream opened" => {
                    "Sandbox Pod changed while runtime stream opened"
                }
                _ => panic!("unexpected authority detail"),
            },
            || "deadline",
        )
        .await;
        assert_eq!(result, expected_result);
        assert_eq!(calls.into_inner(), steps);
    }
    assert_eq!(runtime_stream_remaining(9_999_999_999), 1);
    assert_eq!(runtime_stream_remaining(10_000_000_000), 0);
    assert_eq!(runtime_stream_remaining(u128::MAX), 0);
}
