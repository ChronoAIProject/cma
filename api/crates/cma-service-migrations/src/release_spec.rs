pub use release::{check_release_identity, is_lower_hex};

verus! {

pub open spec fn lower_hex_byte(byte: u8) -> bool {
    (48 <= byte <= 57) || (97 <= byte <= 102)
}

pub open spec fn is_lower_hex_seq(bytes: Seq<u8>, expected_len: int) -> bool {
    bytes.len() == expected_len
        && forall|index: int|
            0 <= index < bytes.len() ==> lower_hex_byte(#[trigger] bytes[index])
}

pub open spec fn lower_hex_rule(bytes: Seq<u8>, expected_len: int, result: bool) -> bool {
    result == is_lower_hex_seq(bytes, expected_len)
}

pub open spec fn release_identity_rule(
    source: Seq<u8>,
    service_matches: bool,
    digest: Option<&[u8]>,
    result: crate::Result<()>,
) -> bool {
    let digest_valid = match digest {
        Some(value) => is_lower_hex_seq(value@, 64),
        None => false,
    };
    let accepted = is_lower_hex_seq(source, 40) && service_matches && digest_valid;
    result == if accepted {
        Ok(())
    } else {
        Err("migration requires the service's immutable release identity")
    }
}

}
