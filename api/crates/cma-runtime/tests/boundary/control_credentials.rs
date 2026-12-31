use cma_runtime::control_credentials::{
    control_request_exempt, control_token_valid, single_control_token,
};

#[test]
fn control_token_format_is_exact() {
    assert!(control_token_valid(
        b"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
    ));
    assert!(!control_token_valid(&[b'a'; 63]));
    assert!(!control_token_valid(&[b'a'; 65]));
    assert!(!control_token_valid(&[b'A'; 64]));
    assert!(!control_token_valid(&[b'g'; 64]));
}

#[test]
fn health_paths_are_exact() {
    for path in ["/livez", "/ready", "/readyz"] {
        assert!(control_request_exempt(path.as_bytes()));
    }
    for path in [
        "/control", "/livez/", "/ready/", "/readyzz", "/READY", "/%72eady",
    ] {
        assert!(!control_request_exempt(path.as_bytes()));
    }
}

#[test]
fn one_header_returns_original_value() {
    assert_eq!(
        single_control_token(Some(b"one"), false),
        Some(b"one".as_slice())
    );
    assert_eq!(single_control_token(Some(b"one"), true), None);
    assert_eq!(single_control_token(None, false), None);
    assert_eq!(single_control_token(Some(b""), false), Some(b"".as_slice()));
}

#[test]
fn runtime_credential_requires_completed_delivery() {
    use cma_runtime::{control_credentials::runtime_credential_installed, decisions::Phase};
    assert!(!runtime_credential_installed(Phase::Provisioned));
    assert!(!runtime_credential_installed(Phase::Installed));
    assert!(runtime_credential_installed(Phase::Credentialed));
}

#[test]
fn unowned_preparation_requires_observed_installation() {
    use cma_runtime::{control_credentials::runtime_unowned_preparation, decisions::Phase};
    assert!(!runtime_unowned_preparation(None));
    assert!(!runtime_unowned_preparation(Some(Phase::Provisioned)));
    assert!(runtime_unowned_preparation(Some(Phase::Installed)));
    assert!(!runtime_unowned_preparation(Some(Phase::Credentialed)));
}

#[test]
fn preparation_gate_is_limited_to_the_original_request_tags() {
    use cma_runtime::control_credentials::{
        runtime_preparation_gate, PreparationGate, PreparationRequest,
    };
    assert_eq!(
        runtime_preparation_gate(PreparationRequest::Resources),
        PreparationGate::Observation
    );
    assert_eq!(
        runtime_preparation_gate(PreparationRequest::CacheSkillArchive),
        PreparationGate::Preparation
    );
    assert_eq!(
        runtime_preparation_gate(PreparationRequest::Other),
        PreparationGate::Credentialed
    );
}
