use cma_core_store::sandbox_storage::exclusive_sessions::claim::rules::{
    exclusive_claim_pause, exclusive_claim_request, exclusive_claim_step, ClaimEnd, ClaimIdentity,
    ClaimStep, PreviousClaim,
};
use cma_core_store::CoreStore;
use cma_kit_mongo::transactions::CommitResolution;
use layer2_core::sandbox::store::{DesktopSessionRequest, SandboxStoreError};
use layer2_core::sandbox::RuntimeBinding;
use layer3_adapter::DesktopOwnership;
use mongodb::Client;

const REQUESTED: ClaimIdentity<'static> = ClaimIdentity {
    sandbox: "sbx_a",
    session: "desktop-a",
    runtime: "runtime-a",
    boot: Some("boot-a"),
};

#[test]
fn a_claim_needs_a_bounded_target_and_the_leased_identity() {
    let check =
        |requested, previous| exclusive_claim_request(requested, previous, "invalid", "conflict");
    let lease = |valid, identity| Some(PreviousClaim { valid, identity });
    let bound = "s".repeat(128);
    let long = "s".repeat(129);
    // The limit counts bytes, not characters.
    let wide = "\u{e9}".repeat(65);
    for (sandbox, session, accepted) in [
        ("sbx_a", "desktop-a", true),
        ("sbx_a", bound.as_str(), true),
        ("sbx_a", long.as_str(), false),
        ("sbx_a", wide.as_str(), false),
        ("", "desktop-a", false),
        (" \t\u{3000}", "desktop-a", false),
        ("sbx_a", "", false),
        ("sbx_a", "\n", false),
    ] {
        let requested = ClaimIdentity {
            sandbox,
            session,
            ..REQUESTED
        };
        let expected = if accepted { Ok(()) } else { Err("invalid") };
        assert_eq!(check(requested, None), expected, "{sandbox:?} {session:?}");
        // A bad target is refused before the lease is compared.
        assert_eq!(check(requested, lease(true, requested)), expected);
        if !accepted {
            assert_eq!(check(requested, lease(false, REQUESTED)), expected);
        }
    }
    assert_eq!(check(REQUESTED, lease(true, REQUESTED)), Ok(()));
    let absent = ClaimIdentity {
        boot: None,
        ..REQUESTED
    };
    assert_eq!(check(absent, lease(true, absent)), Ok(()));
    for (valid, identity) in [
        (false, REQUESTED),
        (
            true,
            ClaimIdentity {
                sandbox: "sbx_b",
                ..REQUESTED
            },
        ),
        (
            true,
            ClaimIdentity {
                session: "desktop-b",
                ..REQUESTED
            },
        ),
        (
            true,
            ClaimIdentity {
                runtime: "runtime-b",
                ..REQUESTED
            },
        ),
        (
            true,
            ClaimIdentity {
                boot: Some("boot-b"),
                ..REQUESTED
            },
        ),
        (true, absent),
    ] {
        assert_eq!(check(REQUESTED, lease(valid, identity)), Err("conflict"));
    }
    assert_eq!(check(absent, lease(true, REQUESTED)), Err("conflict"));
}

#[test]
fn only_a_retryable_end_repeats_the_claim() {
    type End = ClaimEnd<u8, &'static str, &'static str>;
    let step = |end: End| exclusive_claim_step(end, "unavailable");
    let sent = |resolution| step(ClaimEnd::Sent(7, resolution));
    assert_eq!(
        sent(CommitResolution::Committed),
        ClaimStep::Finished(Ok(7))
    );
    assert_eq!(sent(CommitResolution::Retry("driver")), ClaimStep::Again);
    let unavailable = ClaimStep::Finished(Err("unavailable"));
    assert_eq!(sent(CommitResolution::Unknown("driver")), unavailable);
    assert_eq!(sent(CommitResolution::Failed("driver")), unavailable);
    assert_eq!(
        step(ClaimEnd::Refused("live")),
        ClaimStep::Finished(Err("live"))
    );
    assert_eq!(step(ClaimEnd::Driver { transient: true }), ClaimStep::Again);
    assert_eq!(step(ClaimEnd::Driver { transient: false }), unavailable);
}

#[test]
fn a_claim_has_eight_attempts_with_growing_pauses() {
    let pauses: Vec<_> = (0..).map_while(exclusive_claim_pause).collect();
    assert_eq!(pauses, [1, 2, 4, 8, 16, 32, 32, 32]);
    assert_eq!(exclusive_claim_pause(usize::MAX), None);
}

/// No server listens here. A refused request returns its own error, so it never opened a session.
#[tokio::test]
async fn a_refused_claim_never_reaches_the_database() {
    let client = Client::with_uri_str(
        "mongodb://127.0.0.1:1/?serverSelectionTimeoutMS=50&connectTimeoutMS=50",
    )
    .await
    .unwrap();
    let store = CoreStore::new(client.database("desktop_claim_fixture"));
    let request = DesktopSessionRequest {
        sandbox_id: layer2_core::SandboxId("sbx_a".into()),
        session_id: "desktop-a".into(),
        runtime: RuntimeBinding {
            boot_id: Some("boot-a".into()),
            runtime_id: "runtime-a".into(),
            runtime_version: "version".into(),
            provision_generation: Some(4),
            bound_at: "1970-01-01T00:00:00Z".into(),
        },
    };
    let lease = DesktopOwnership {
        sandbox_id: "sbx_a".into(),
        session_id: "desktop-a".into(),
        runtime_id: "runtime-a".into(),
        boot_id: Some("boot-a".into()),
        epoch: 4,
        issued_at_ms: 1_000,
        expires_at_ms: 2_000,
    };
    lease.validate().unwrap();
    let claim = async |request: &DesktopSessionRequest, previous: Option<&DesktopOwnership>| {
        store
            .claim_exclusive_desktop(request, previous, std::convert::identity)
            .await
            .err()
            .unwrap()
    };
    let blank = DesktopSessionRequest {
        session_id: " ".into(),
        ..request.clone()
    };
    let invalid = SandboxStoreError::InvalidTransaction("invalid desktop claim request");
    assert_eq!(claim(&blank, None).await, invalid);
    assert_eq!(claim(&blank, Some(&lease)).await, invalid);
    for foreign in [
        DesktopOwnership {
            epoch: 0,
            ..lease.clone()
        },
        DesktopOwnership {
            sandbox_id: "sbx_b".into(),
            ..lease.clone()
        },
        DesktopOwnership {
            session_id: "desktop-b".into(),
            ..lease.clone()
        },
        DesktopOwnership {
            runtime_id: "runtime-b".into(),
            ..lease.clone()
        },
        DesktopOwnership {
            boot_id: None,
            ..lease.clone()
        },
    ] {
        assert_eq!(
            claim(&request, Some(&foreign)).await,
            SandboxStoreError::Conflict
        );
    }
    // An accepted request does reach for the server and reports it as unavailable.
    for previous in [None, Some(&lease)] {
        assert!(matches!(
            claim(&request, previous).await,
            SandboxStoreError::Unavailable(_)
        ));
    }
}
