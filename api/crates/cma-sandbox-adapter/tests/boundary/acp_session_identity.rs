#[test]
fn acp_session_identity_preserves_unicode_and_byte_boundaries() {
    use cma_sandbox_adapter::acp_session_validation::{validate, Refusal};

    for scalar in ['\0', '\u{1f}', '\u{7f}', '\u{80}', '\u{9f}'] {
        assert_eq!(validate(&scalar.to_string()), Err(Refusal::Invalid));
    }
    for scalar in [' ', '~', '\u{a0}', '\u{ad}', '\u{200b}'] {
        assert_eq!(validate(&scalar.to_string()), Ok(()));
    }
    for value in ["x".repeat(1024), "é".repeat(512)] {
        assert_eq!(validate(&value), Ok(()));
    }
    for value in [String::new(), "x".repeat(1025), format!("{}x", "é".repeat(512))] {
        assert_eq!(validate(&value), Err(Refusal::Invalid));
    }
    // The Rust Unicode category is the source of the original policy.
    for scalar in (0..=0x10ffff).filter_map(char::from_u32) {
        assert_eq!(validate(scalar.encode_utf8(&mut [0; 4])).is_err(), scalar.is_control());
    }
}

#[test]
fn acp_session_projection_preserves_legacy_and_bounded_returns() {
    use cma_sandbox_adapter::acp_session_validation::{project_session, Refusal};

    assert_eq!(project_session(None, true), Err(Refusal::Missing));
    assert_eq!(project_session(None, false), Err(Refusal::Missing));
    for value in [String::new(), "\u{9f}".into(), "x".repeat(1_025)] {
        assert_eq!(project_session(Some(&value), true), Err(Refusal::Invalid));
        assert_eq!(project_session(Some(&value), false), Ok(value.as_str()));
    }
    let value = "é".repeat(512);
    let borrowed = project_session(Some(&value), true).unwrap();
    assert_eq!(borrowed, value);
    assert!(std::ptr::eq(borrowed.as_ptr(), value.as_ptr()));
}
