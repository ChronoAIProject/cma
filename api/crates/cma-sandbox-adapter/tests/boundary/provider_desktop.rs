use cma_runtime_wire::{
    desktop_ownership::{DesktopOwnership, DesktopOwnershipChallenge},
    runtime::RuntimeHandle,
};
use cma_sandbox_adapter::{
    hosted_provider_desktop::{challenge_deadline, pending_matches},
    hosted_provider_desktop_control::Authority,
    hosted_provider_desktop_io as io,
    hosted_provider_desktop_policy::{DesktopBootRoute, DesktopReadyRoute},
};
use std::time::Duration;
use tokio::time::Instant;

#[test]
fn actual_pending_and_renewal_keep_original_authority() {
    let handle = RuntimeHandle::new("runtime");
    let owner = DesktopOwnership {
        sandbox_id: "sandbox".into(),
        session_id: "session".into(),
        runtime_id: "runtime".into(),
        boot_id: Some("boot".into()),
        epoch: 7,
        issued_at_ms: 1,
        expires_at_ms: 100,
    };
    let challenge = DesktopOwnershipChallenge {
        nonce: "original".into(),
        valid_for_ms: 10000,
    };
    let different = DesktopOwnershipChallenge {
        nonce: "original".into(),
        valid_for_ms: 9999,
    };
    let now = Instant::now();
    let deadline = challenge_deadline(now, &challenge).ok().unwrap();
    assert_eq!(deadline, now + Duration::from_secs(10));
    assert!(challenge_deadline(now, &different).is_err());
    assert!(pending_matches(
        &challenge,
        &handle,
        Some("sandbox"),
        &handle,
        &owner,
        &challenge
    ));
    assert!(!pending_matches(
        &challenge,
        &handle,
        Some("sandbox"),
        &handle,
        &owner,
        &different
    ));
    assert!(!pending_matches(
        &challenge, &handle, None, &handle, &owner, &challenge
    ));
    let mut authority = Authority::new(owner.clone(), deadline);
    assert!(authority.is_live());
    assert!(authority.allows_renewal(&owner));
    let mut stale = owner.clone();
    stale.issued_at_ms = 0;
    assert!(!authority.allows_renewal(&stale));
    assert!(authority.remember_challenge(&challenge, deadline));
    assert!(!authority.remember_challenge(&challenge, deadline));
    assert!(authority.take_challenge(&different).is_none());
    assert!(authority.take_challenge(&challenge).is_none());
    assert!(authority.remember_challenge(&challenge, deadline));
    assert_eq!(authority.take_challenge(&challenge), Some(deadline));
    authority.retire();
    assert!(!authority.is_live());
    assert!(!authority.allows_renewal(&owner));
}

#[test]
fn actual_readiness_and_redacted_diagnostics() {
    let legacy = io::decode_readiness(br#"{"status":"ready"}"#).unwrap();
    assert_eq!(
        io::boot_route(&legacy, Some("boot")),
        DesktopBootRoute::ProveLegacy
    );
    assert_eq!(io::ready_route(&legacy), DesktopReadyRoute::Ready);
    let malformed =
        io::decode_readiness(br#"{"status":"ready","boot_id":null,"desktop":null}"#).unwrap();
    assert_eq!(
        io::boot_route(&malformed, Some("boot")),
        DesktopBootRoute::Refuse
    );
    assert_eq!(io::ready_route(&malformed), DesktopReadyRoute::Refuse);
    let valid =
        io::decode_readiness(br#"{"status":"ready","boot_id":"boot","desktop":"restarting"}"#)
            .unwrap();
    assert_eq!(
        io::boot_route(&valid, Some("boot")),
        DesktopBootRoute::Ready
    );
    assert_eq!(io::ready_route(&valid), DesktopReadyRoute::Starting);
    let response = http::Response::builder()
        .status(503)
        .header("x-cma-desktop-state", "failed")
        .header(http::header::RETRY_AFTER, "3")
        .body(Some(
            br#"{"code":"desktop_unavailable","detail":"synthetic private text"}"#.to_vec(),
        ))
        .unwrap();
    let observed = io::redacted_refusal(&response);
    assert_eq!(observed.status, Some(503));
    assert_eq!(observed.code, Some("desktop_unavailable"));
    assert_eq!(observed.desktop_state, Some("failed"));
    assert_eq!(observed.retry_after_seconds, Some(3));
    let response = http::Response::builder()
        .status(503)
        .header("x-cma-desktop-state", "failed")
        .header("x-cma-desktop-state", "foreign")
        .body(Some(vec![b' '; 1025]))
        .unwrap();
    let observed = io::redacted_refusal(&response);
    assert_eq!(observed.code, None);
    assert_eq!(observed.desktop_state, None);
}
