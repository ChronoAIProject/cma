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

#[test]
fn retirement_custody_keeps_the_legacy_optional_fields_and_strict_reader() {
    let (mut recovery, authority) = recorded();
    recovery.previous_token_generation = None;
    recovery.authorization_updated = false;
    recovery.admitted = Some(RetirementAuthorityVersion {
        token_generation: None,
        ..authority
    });
    let serialized = serde_json::to_value(recovery).unwrap();
    let mut legacy = serde_json::json!({
        "newer_than_ms": recovery.newer_than_ms,
        "expected_scope": recovery.expected_scope,
        "admitted": {
            "grant": authority.grant,
            "scope": authority.scope,
            "granted_at_ms": authority.granted_at_ms,
        },
    });
    assert_eq!(serialized, legacy);
    assert_eq!(
        serde_json::from_value::<RetirementCredentialRecovery>(legacy.clone()).unwrap(),
        recovery
    );
    legacy["admitted"]["unknown"] = serde_json::json!(true);
    assert!(serde_json::from_value::<RetirementCredentialRecovery>(legacy).is_err());

    recovery.previous_token_generation = Some(2);
    recovery.authorization_updated = true;
    recovery.admitted.as_mut().unwrap().token_generation = Some(3);
    let serialized = serde_json::to_value(recovery).unwrap();
    assert_eq!(serialized["previous_token_generation"], 2);
    assert_eq!(serialized["authorization_updated"], true);
    assert_eq!(serialized["admitted"]["token_generation"], 3);
    assert_eq!(
        serde_json::from_value::<RetirementCredentialRecovery>(serialized).unwrap(),
        recovery
    );
}
