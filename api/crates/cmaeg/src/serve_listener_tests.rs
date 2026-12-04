use super::validate_replica_mode;
use std::{ffi::OsStr, io};

#[test]
fn kubernetes_non_replica_wildcard_listener_is_refused() {
    let error = validate_replica_mode(
        false,
        "0.0.0.0:8090".parse().unwrap(),
        Some(OsStr::new("kubernetes.default.svc")),
    )
    .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    assert_eq!(
        error.to_string(),
        "non-replica mode is refused on non-loopback listen addresses in Kubernetes clusters; CMAEG_REPLICAS_ENABLED=true is required",
    );
}

#[test]
fn kubernetes_non_replica_loopback_listener_is_allowed() {
    for listen in ["127.0.0.1:8090", "127.0.0.2:0", "[::1]:8090", "[::1]:0"] {
        validate_replica_mode(false, listen.parse().unwrap(), Some(OsStr::new(""))).unwrap();
    }
}

#[test]
fn non_cluster_non_replica_wildcard_listener_is_allowed() {
    for listen in ["0.0.0.0:8090", "[::]:8090"] {
        validate_replica_mode(false, listen.parse().unwrap(), None).unwrap();
    }
}

#[test]
fn kubernetes_replica_wildcard_listener_is_allowed() {
    for listen in ["0.0.0.0:8090", "[::]:8090"] {
        validate_replica_mode(true, listen.parse().unwrap(), Some(OsStr::new(""))).unwrap();
    }
}

#[test]
fn kubernetes_presence_refuses_all_non_loopback_listeners_even_on_ephemeral_ports() {
    for listen in [
        "0.0.0.0:0",
        "192.0.2.1:8090",
        "[::]:8090",
        "[2001:db8::1]:0",
    ] {
        let error = validate_replica_mode(false, listen.parse().unwrap(), Some(OsStr::new("")))
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{listen}");
    }
}

#[cfg(unix)]
#[test]
fn non_unicode_kubernetes_presence_also_refuses_non_replica_mode() {
    use std::os::unix::ffi::OsStrExt;

    assert!(validate_replica_mode(
        false,
        "0.0.0.0:8090".parse().unwrap(),
        Some(OsStr::from_bytes(&[0xff])),
    )
    .is_err());
}
