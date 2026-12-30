use cma_operation_runner::agent_ownership::incarnation::{
    first_mount_marker, incarnation_claim_allowed, mount_columns, pod_mount_evidence,
    prior_incarnation_matches, safe_incarnation, safe_token, select_pod_mount,
    terminated_incarnation_filter, token_byte, IncarnationIdentity, MountObservation,
    PodMountEvidence,
};
use mongodb::bson::doc;

#[test]
fn process_incarnation_requires_exact_pid_and_byte_bounds() {
    let last = "x".repeat(128);
    let first_refused = "x".repeat(129);
    assert!(incarnation_claim_allowed(1, "pod-1", &last));
    assert!(!incarnation_claim_allowed(0, "pod-1", &last));
    assert!(!incarnation_claim_allowed(2, "pod-1", &last));
    assert!(!incarnation_claim_allowed(1, "", &last));
    assert!(!incarnation_claim_allowed(1, "pod/1", &last));
    assert!(!incarnation_claim_allowed(1, "pod-1", ""));
    assert!(!incarnation_claim_allowed(1, "pod-1", &first_refused));
    assert!(incarnation_claim_allowed(1, "pod-1", &"é".repeat(64)));
    assert!(!incarnation_claim_allowed(1, "pod-1", &"é".repeat(65)));
}

#[test]
fn incarnation_tokens_require_the_complete_ascii_shape() {
    for byte in [b'A', b'Z', b'a', b'z', b'0', b'9', b'-', b'_'] {
        assert!(token_byte(byte));
    }
    for byte in [b'@', b'[', b'`', b'{', b'.', b'/', 0xff] {
        assert!(!token_byte(byte));
    }

    let last = "x".repeat(128);
    let first_refused = "x".repeat(129);
    assert!(safe_token(&last));
    assert!(!safe_token(&first_refused));
    assert!(!safe_token(""));
    assert!(!safe_token("é"));
    assert!(safe_incarnation(format!("{last}/{last}").as_bytes()));
    assert!(!safe_incarnation(
        format!("{first_refused}/{last}").as_bytes()
    ));
    assert!(!safe_incarnation(
        format!("{last}/{first_refused}").as_bytes()
    ));
    for refused in ["", "api", "/1", "api/", "api//1", "api/1/", "api/é"] {
        assert!(!safe_incarnation(refused.as_bytes()), "{refused:?}");
    }
}

#[test]
fn terminal_incarnation_requires_an_exact_distinct_prior_record() {
    let current = IncarnationIdentity {
        pod_uid: "pod-1",
        container_incarnation: "api/next",
        instance_id: "member-next",
    };
    let prior = IncarnationIdentity {
        pod_uid: "pod-1",
        container_incarnation: "api/prev",
        instance_id: "member-prev",
    };
    assert!(prior_incarnation_matches(current, prior));
    for refuse in [
        IncarnationIdentity {
            pod_uid: "pod-2",
            ..prior
        },
        IncarnationIdentity {
            container_incarnation: current.container_incarnation,
            ..prior
        },
        IncarnationIdentity {
            container_incarnation: "api/",
            ..prior
        },
        IncarnationIdentity {
            instance_id: current.instance_id,
            ..prior
        },
        IncarnationIdentity {
            instance_id: "",
            ..prior
        },
    ] {
        assert!(!prior_incarnation_matches(current, refuse));
    }
    assert_eq!(
        terminated_incarnation_filter(),
        doc! {
            "terminated_by_incarnation": { "$type": "string", "$ne": "" },
            "expires_at": { "$type": "date" },
            "$expr": { "$lte": ["$expires_at", "$$NOW"] },
        }
    );
}

#[test]
fn pod_mount_uses_the_first_marker_and_exact_mount_point() {
    assert_eq!(first_mount_marker(b"x/o/z/o/", b"/o/"), Some(1));
    assert_eq!(first_mount_marker(b"/o/", b""), None);
    assert_eq!(first_mount_marker(b"/o", b"/o/"), None);

    let evidence = |root, point| pod_mount_evidence(root, point, "/v/", "/c/");
    assert_eq!(evidence("r/v/empty-dir", "/tmp"), PodMountEvidence::Volume);
    assert_eq!(
        evidence("r/v/empty-dir", "/tmp/other"),
        PodMountEvidence::Other
    );
    assert_eq!(
        evidence("r/c/a/1", "/dev/termination-log"),
        PodMountEvidence::Container(4)
    );
    assert_eq!(
        evidence("r/c/a/1/c/b/2", "/dev/termination-log"),
        PodMountEvidence::Other
    );
}

#[test]
fn pod_mount_requires_a_volume_and_keeps_the_last_valid_log() {
    let log = "/dev/termination-log";
    let first = MountObservation {
        root: "r/c/a/1",
        mount_point: log,
    };
    let last = MountObservation {
        root: "r/c/b/2",
        mount_point: log,
    };
    let invalid = MountObservation {
        root: "r/c/c/",
        mount_point: log,
    };
    let volume = MountObservation {
        root: "r/v/volume",
        mount_point: "/tmp",
    };
    assert_eq!(select_pod_mount(&[], "/v/", "/c/"), None);
    assert_eq!(select_pod_mount(&[first], "/v/", "/c/"), None);
    assert_eq!(select_pod_mount(&[volume, invalid], "/v/", "/c/"), None);
    assert_eq!(
        select_pod_mount(&[first, last, invalid, volume], "/v/", "/c/"),
        Some(("r/c/b/2", 4))
    );
}

#[test]
fn mount_columns_require_root_and_mount_point_in_order() {
    assert!(mount_columns(&["1", "0", "8:1", "/volume"]).is_none());
    let row = mount_columns(&["1", "0", "8:1", "/volume", "/tmp", "rw"]).unwrap();
    assert_eq!((row.root, row.mount_point), ("/volume", "/tmp"));
}
