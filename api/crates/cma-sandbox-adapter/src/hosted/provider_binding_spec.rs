verus! {

pub open spec fn binding_identity_matches_rule(current: &str, requested: &str, result: bool) -> bool {
    result <==> current@ == requested@
}

pub open spec fn binding_hex_byte(byte: u8) -> bool {
    (48 <= byte <= 57) || (97 <= byte <= 102) || (65 <= byte <= 70)
}

pub open spec fn native_binding_digest_rule(digest: Seq<u8>, allowed: bool) -> bool {
    allowed <==> digest.len() == 64 && (forall |i: int| 0 <= i < digest.len() ==> binding_hex_byte(#[trigger] digest[i]))
}

}
