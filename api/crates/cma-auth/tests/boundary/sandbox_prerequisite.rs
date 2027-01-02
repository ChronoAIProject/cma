use cma_auth::rules::sandbox_prerequisite_rules::{
    legacy_renewal_available, sandbox_auth_checkpoint,
    SandboxAuthCheckpoint::{
        AccessLifetime, AccessToken, AfterRefresh, BeforeRefresh, Mode, Subject,
    },
    SandboxAuthRefusal::{SetupRequired, Unavailable},
};

#[test]
fn sandbox_auth_requires_present_legacy_renewal_text() {
    assert!(!legacy_renewal_available(None));
    assert!(!legacy_renewal_available(Some(false)));
    assert!(legacy_renewal_available(Some(true)));
}

#[test]
fn sandbox_auth_preserves_owner_and_refresh_precedence() {
    assert_eq!(
        sandbox_auth_checkpoint(Mode { provider: false }),
        Err(Unavailable)
    );
    assert_eq!(sandbox_auth_checkpoint(Mode { provider: true }), Ok(()));
    for (stored, expected) in [
        (None, Err(SetupRequired)),
        (Some("other"), Err(Unavailable)),
        (Some("owner"), Ok(())),
    ] {
        assert_eq!(
            sandbox_auth_checkpoint(Subject {
                expected: "owner",
                stored
            }),
            expected
        );
    }
    assert_eq!(
        sandbox_auth_checkpoint(BeforeRefresh { renewable: false }),
        Err(SetupRequired)
    );
    assert_eq!(
        sandbox_auth_checkpoint(BeforeRefresh { renewable: true }),
        Ok(())
    );
    assert_eq!(
        sandbox_auth_checkpoint(AfterRefresh { renewable: false }),
        Err(SetupRequired)
    );
    assert_eq!(
        sandbox_auth_checkpoint(AfterRefresh { renewable: true }),
        Ok(())
    );
    for unusable in [None, Some(false)] {
        assert_eq!(
            sandbox_auth_checkpoint(AccessToken(unusable)),
            Err(Unavailable)
        );
    }
    assert_eq!(sandbox_auth_checkpoint(AccessToken(Some(true))), Ok(()));
    for (remaining, expected) in [
        (None, Err(Unavailable)),
        (Some(0), Err(Unavailable)),
        (Some(1), Ok(())),
        (Some(u128::MAX), Ok(())),
    ] {
        assert_eq!(sandbox_auth_checkpoint(AccessLifetime(remaining)), expected);
    }
}
