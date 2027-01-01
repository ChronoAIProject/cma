use cma_access::startup_credential::{
    startup_credential_access, StartupCredentialAccess as Access, StartupCredentialKey,
};

#[test]
fn only_the_live_numbered_open_waits_for_replacement() {
    let current = StartupCredentialKey {
        generation: 1,
        provider_key_id: "original",
        expires_at: Some(100),
    };
    let next = StartupCredentialKey {
        generation: 2,
        provider_key_id: "replacement",
        expires_at: Some(110),
    };

    for (delivered, current, pending, head, now, numbered, live, expected) in [
        (true, Some(current), None, 1, 99, None, None, Access::Enroll),
        (
            true,
            Some(current),
            Some(next),
            2,
            99,
            Some(9),
            Some(9),
            Access::Wait,
        ),
        (
            true,
            Some(next),
            None,
            2,
            99,
            Some(9),
            Some(9),
            Access::Enroll,
        ),
        (
            false,
            Some(current),
            Some(next),
            2,
            99,
            Some(9),
            Some(9),
            Access::Refuse,
        ),
        (
            true,
            None,
            Some(next),
            2,
            99,
            Some(9),
            Some(9),
            Access::Refuse,
        ),
        (
            true,
            Some(current),
            Some(next),
            2,
            100,
            Some(9),
            Some(9),
            Access::Refuse,
        ),
        (
            true,
            Some(current),
            Some(next),
            2,
            99,
            None,
            Some(9),
            Access::Refuse,
        ),
        (
            true,
            Some(current),
            Some(next),
            2,
            99,
            Some(8),
            Some(9),
            Access::Refuse,
        ),
        (
            true,
            Some(current),
            Some(next),
            2,
            99,
            Some(0),
            Some(0),
            Access::Refuse,
        ),
        (
            true,
            Some(current),
            Some(next),
            3,
            99,
            Some(9),
            Some(9),
            Access::Refuse,
        ),
        (
            true,
            Some(current),
            Some(current),
            1,
            99,
            Some(9),
            Some(9),
            Access::Refuse,
        ),
        (
            true,
            Some(current),
            Some(StartupCredentialKey {
                provider_key_id: "original",
                ..next
            }),
            2,
            99,
            Some(9),
            Some(9),
            Access::Refuse,
        ),
        (
            true,
            Some(current),
            Some(StartupCredentialKey {
                expires_at: Some(99),
                ..next
            }),
            2,
            99,
            Some(9),
            Some(9),
            Access::Refuse,
        ),
    ] {
        assert_eq!(
            startup_credential_access(delivered, current, pending, head, Some(now), numbered, live),
            expected,
        );
    }
}
