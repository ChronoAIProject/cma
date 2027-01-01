use cma_sandbox_adapter::receiver_incarnation_policy::receiver_expected_container;
use cma_sandbox_adapter::runtime_recovery_policy::{
    recovery_arg_no_nul, recovery_argument_size, recovery_command_allowed,
    recovery_output_fits, recovery_sandbox_matches,
    retained_pod_binding_matches, RetainedPodBinding, ARGUMENT_LIMIT, IO_LIMIT,
};

#[test]
fn native_recovery_command_checks_raw_argv_and_exact_byte_limits() {
    assert!(recovery_arg_no_nul(&[0xc3, 0xa9]));
    assert!(!recovery_arg_no_nul(b"arg\0ument"));
    assert_eq!(
        recovery_argument_size(ARGUMENT_LIMIT, 0),
        Some(ARGUMENT_LIMIT)
    );
    assert_eq!(recovery_argument_size(ARGUMENT_LIMIT, 1), None);
    assert_eq!(recovery_argument_size(usize::MAX, 1), None);

    let program = b"/runtime";
    assert!(recovery_command_allowed(program, &[], IO_LIMIT));
    assert!(!recovery_command_allowed(program, &[], IO_LIMIT + 1));
    assert!(!recovery_command_allowed(b"runtime", &[], 0));
    assert!(!recovery_command_allowed(b"/runtime\0", &[], 0));
    assert!(!recovery_command_allowed(
        program,
        &["nul\0byte".to_owned()],
        0
    ));
    assert!(recovery_command_allowed(
        program,
        &vec![String::new(); 64],
        0
    ));
    assert!(!recovery_command_allowed(
        program,
        &vec![String::new(); 65],
        0
    ));

    let full = "é".repeat((ARGUMENT_LIMIT - program.len()) / 2);
    assert!(recovery_command_allowed(program, &[full.clone()], 0));
    assert!(!recovery_command_allowed(
        program,
        &[full, "x".to_owned()],
        0
    ));
    assert!(recovery_output_fits(IO_LIMIT));
    assert!(!recovery_output_fits(IO_LIMIT + 1));
}

#[test]
fn native_recovery_requires_exact_sandbox_and_complete_container_identity() {
    assert!(recovery_sandbox_matches("sandbox", "uid", "sandbox", "uid"));
    assert!(!recovery_sandbox_matches(
        "sandbox",
        "uid",
        "replacement",
        "uid"
    ));
    assert!(!recovery_sandbox_matches(
        "sandbox",
        "uid",
        "sandbox",
        "replacement"
    ));
    for (id, restarts, expected) in [
        (Some("container"), Some(0), Some("container")),
        (Some("container"), Some(i32::MAX), Some("container")),
        (None, Some(0), None),
        (Some(""), Some(0), None),
        (Some("container"), None, None),
        (Some("container"), Some(-1), None),
    ] {
        assert_eq!(receiver_expected_container(id, restarts), expected);
    }
    let original = RetainedPodBinding {
        sandbox_name: "sandbox",
        sandbox_uid: "sandbox-uid",
        pod_name: "pod",
        pod_uid: "pod-uid",
        ipv6: false,
        address: 1,
        generation: Some(7),
        container: Some("process"),
        restarts: Some(0),
    };
    assert!(retained_pod_binding_matches(original, original));
    for changed in [
        RetainedPodBinding {
            sandbox_name: "other",
            ..original
        },
        RetainedPodBinding {
            sandbox_uid: "other",
            ..original
        },
        RetainedPodBinding {
            pod_name: "other",
            ..original
        },
        RetainedPodBinding {
            pod_uid: "other",
            ..original
        },
        RetainedPodBinding {
            ipv6: true,
            ..original
        },
        RetainedPodBinding {
            address: 2,
            ..original
        },
        RetainedPodBinding {
            generation: None,
            ..original
        },
        RetainedPodBinding {
            container: None,
            ..original
        },
        RetainedPodBinding {
            restarts: Some(1),
            ..original
        },
    ] {
        assert!(!retained_pod_binding_matches(changed, original));
    }
}
