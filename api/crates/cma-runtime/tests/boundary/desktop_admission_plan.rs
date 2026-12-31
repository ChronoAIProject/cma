use cma_runtime::desktop_admission::DesktopSession;
use cma_runtime::desktop_admission_plan::*;

#[test]
fn desktop_challenge_request_contract() {
    assert!(desktop_challenge_request(
        "sandbox",
        "sandbox",
        "\u{2003}runtime "
    ));
    assert!(!desktop_challenge_request(
        "sandbox",
        "sandbox",
        "\u{2003} "
    ));
    assert!(!desktop_challenge_request("sandbox", "other", "runtime"));
    let limit = "λ".repeat(256);
    assert_eq!(limit.len(), 512);
    assert!(desktop_challenge_request("sandbox", "sandbox", &limit));
    assert!(!desktop_challenge_request(
        "sandbox",
        "sandbox",
        &(limit + "x")
    ));
}

#[test]
fn desktop_confirmation_mode_contract() {
    assert_eq!(
        desktop_confirmation_mode::<u64>(None),
        DesktopConfirmationMode::Fresh
    );
    assert_eq!(
        desktop_confirmation_mode(Some(17u64)),
        DesktopConfirmationMode::Renewal(17)
    );
}

#[test]
fn desktop_takeover_contract() {
    let offered = DesktopSession {
        sandbox: "sandbox",
        runtime: "runtime",
        boot: None,
        session: "session",
        epoch: 7,
    };
    assert_eq!(
        desktop_takeover(Some(8), offered, 17),
        DesktopTakeover::Stale
    );
    assert_eq!(
        desktop_takeover(Some(7), offered, u64::MAX),
        DesktopTakeover::Stale
    );
    assert_eq!(
        desktop_takeover(Some(6), offered, u64::MAX),
        DesktopTakeover::ClearDeadlineAndRefuse
    );
    assert_eq!(
        desktop_takeover(Some(6), offered, 17),
        DesktopTakeover::Advance(18)
    );
    assert_eq!(
        desktop_takeover(None, offered, 0),
        DesktopTakeover::Advance(1)
    );
}

#[test]
fn desktop_takeover_write_contract() {
    assert_eq!(
        desktop_takeover_write(true),
        DesktopTakeoverWrite::InstallDirectly
    );
    assert_eq!(
        desktop_takeover_write(false),
        DesktopTakeoverWrite::TombstoneBeforeDrain
    );
}
