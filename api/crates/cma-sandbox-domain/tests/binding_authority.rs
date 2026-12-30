use cma_sandbox_domain::binding::{
    authority_rules::{
        binding_credential_bytes_valid, binding_generation_is_current,
        binding_preparation_is_current, binding_preparation_window_valid,
    },
    credential::ProvidedCredential,
};

#[test]
fn binding_authority_checks_exact_input_and_time() {
    assert!(binding_generation_is_current(7, None, false));
    assert!(binding_generation_is_current(7, Some(7), true));
    assert!(!binding_generation_is_current(7, None, true));
    assert!(!binding_generation_is_current(7, Some(6), false));
    assert!(binding_credential_bytes_valid(b"a"));
    assert!(binding_credential_bytes_valid(&vec![b'a'; 4096]));
    assert!(!binding_credential_bytes_valid(&vec![b'a'; 4097]));
    assert!(!binding_credential_bytes_valid(b""));
    assert!(!binding_credential_bytes_valid(b"one two"));
    assert!(!binding_credential_bytes_valid(b"one\x7ftwo"));
    let native = ProvidedCredential::new("é".into()).unwrap();
    assert_eq!(native.expose(), "é");
    assert_eq!(format!("{native:?}"), "ProvidedCredential(<redacted>)");
    assert!(ProvidedCredential::new("one\n".into()).is_err());
    assert!(binding_preparation_window_valid(1, 604801));
    assert!(!binding_preparation_window_valid(1, 604802));
    assert!(!binding_preparation_window_valid(0, 1));
    assert!(!binding_preparation_window_valid(i64::MIN, i64::MAX));
    assert!(binding_preparation_window_valid(i64::MAX - 1, i64::MAX));
    assert!(binding_preparation_is_current(1, 3, 1));
    assert!(binding_preparation_is_current(1, 3, 2));
    assert!(!binding_preparation_is_current(1, 3, 3));
    assert!(!binding_preparation_is_current(1, 3, 0));
}
