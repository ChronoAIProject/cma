use cma_auth::rules::{local_key_name_fields, local_key_name_offset, valid_local_key_identifier};

#[test]
fn local_id_uses_its_original_length_and_alphabet() {
    assert!(!valid_local_key_identifier(""));
    assert!(valid_local_key_identifier("a.-_1"));
    assert!(valid_local_key_identifier(&"a".repeat(128)));
    assert!(!valid_local_key_identifier(&"a".repeat(129)));
    assert!(!valid_local_key_identifier("a/b"));
    assert!(!valid_local_key_identifier("é"));
}

#[test]
fn local_name_carries_the_exact_valid_fields() {
    assert_eq!(local_key_name_fields("dev", "ID-1"), Some(("dev", "ID-1")));
    assert_eq!(local_key_name_fields("", "ID-1"), None);
    assert_eq!(local_key_name_fields("dev", "bad/key"), None);
}

#[test]
fn lookup_requires_the_original_deployment_prefix() {
    assert_eq!(local_key_name_offset(b"cma:dev:key", b"dev"), Some(8));
    assert_eq!(local_key_name_offset(b"cma:other:key", b"dev"), None);
    assert_eq!(local_key_name_offset(b"cma:dev2:key", b"dev"), None);
    assert_eq!(local_key_name_offset(b"else:dev:key", b"dev"), None);
    assert_eq!(
        local_key_name_offset("cma:开发:key".as_bytes(), "开发".as_bytes()),
        Some(11)
    );
}
