use cma_sandbox_domain::provision::{RetirementAuthorityVersion, RetirementCredentialRecovery};

fn recorded() -> (RetirementCredentialRecovery, RetirementAuthorityVersion) {
    let previous = RetirementAuthorityVersion {
        grant: [21; 16],
        scope: [34; 32],
        granted_at_ms: 45,
        token_generation: Some(51),
    };
    (
        RetirementCredentialRecovery {
            newer_than_ms: 45,
            expected_scope: [34; 32],
            previous_token_generation: Some(51),
            authorization_updated: false,
            admitted: Some(previous),
        },
        previous,
    )
}

#[test]
fn retirement_credential_requires_fresh_scope_authority() {
    let (recovery, identical) = recorded();
    assert!(!recovery.admits(identical));
    assert!(!recovery.admits(RetirementAuthorityVersion {
        token_generation: None,
        granted_at_ms: 46,
        ..identical
    }));
    let renewed = RetirementAuthorityVersion {
        token_generation: Some(52),
        ..identical
    };
    assert!(recovery.admits(renewed));
    assert!(!recovery.admits(RetirementAuthorityVersion {
        scope: [35; 32],
        ..renewed
    }));
    let legacy = RetirementCredentialRecovery {
        previous_token_generation: None,
        authorization_updated: true,
        ..recovery
    };
    assert!(legacy.admits(RetirementAuthorityVersion {
        scope: [35; 32],
        ..renewed
    }));
    assert!(!legacy.admits(RetirementAuthorityVersion {
        token_generation: None,
        ..identical
    }));
}

#[test]
fn retirement_replacement_preserves_exact_authority() {
    let (recovery, previous) = recorded();
    let renewed = RetirementAuthorityVersion {
        token_generation: Some(52),
        ..previous
    };
    assert!(recovery.replacement_admission(previous).is_none());
    assert_eq!(
        recovery.replacement_admission(renewed),
        Some(RetirementCredentialRecovery {
            newer_than_ms: 45,
            expected_scope: [34; 32],
            previous_token_generation: Some(51),
            authorization_updated: false,
            admitted: Some(renewed),
        })
    );
    assert!(recovery
        .replacement_admission(RetirementAuthorityVersion {
            grant: [22; 16],
            ..renewed
        })
        .is_none());
    assert!(recovery
        .replacement_admission(RetirementAuthorityVersion {
            token_generation: None,
            granted_at_ms: 46,
            ..renewed
        })
        .is_none());
}
