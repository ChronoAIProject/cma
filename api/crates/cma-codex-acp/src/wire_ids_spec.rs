use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn lower_hex(byte: u8) -> bool {
    (48 <= byte <= 57) || (97 <= byte <= 102)
}

pub open spec fn hex_digit(byte: u8) -> bool {
    lower_hex(byte) || (65 <= byte <= 70)
}

pub open spec fn receipt_rule(bytes: Seq<u8>, result: bool) -> bool {
    result == (bytes.len() == 64 && forall |i: int| 0 <= i < bytes.len() ==> lower_hex(#[trigger] bytes[i]))
}

pub open spec fn binding_digest_rule(bytes: Seq<u8>, result: bool) -> bool {
    result == (bytes.len() == 67 && bytes.take(3) =~= seq![b'v', b'1', b':']
        && receipt_rule(bytes.skip(3), true))
}

pub open spec fn dispatch_prefix() -> Seq<u8> {
    seq![b'c', b'm', b'a', b'-', b'p', b'r', b'o', b'm', b'p', b't', b'-', b'v', b'1', b'-']
}

pub open spec fn dispatch_key_rule(bytes: Seq<u8>, result: bool) -> bool {
    let suffix = bytes.skip(14);
    result == (bytes.len() == 78 && bytes.take(14) =~= dispatch_prefix()
        && forall |i: int| 0 <= i < suffix.len() ==> hex_digit(#[trigger] suffix[i]))
}

}
