use cma_types::ids::validation::{byte_prefix, id_bytes, lower_hex};

#[test]
fn id_bytes_boundary() {
    let result = id_bytes(b"doc_00000000000000000000000000000000", b"doc_");
    assert!(result);
    assert!(!id_bytes(b"doc_00000000000000000000000000000000", b"dcm_"));
}

#[test]
fn prefix_boundary() {
    let result = byte_prefix(b"ab", b"ac");
    assert!(!result);
    assert!(byte_prefix(b"ab", b"a"));
}

#[test]
fn hex_boundary() {
    assert!(lower_hex(b"a0f", 3));
    assert!(lower_hex(b"", 0));
    assert!(!lower_hex(b"A0f", 3));
    assert!(!lower_hex(b"a0g", 3));
    assert!(!lower_hex(b"a0f", 4));
}
