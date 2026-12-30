verus! {

pub open spec fn connection_byte(byte: u8) -> bool {
    65 <= byte <= 90 || 97 <= byte <= 122 || 48 <= byte <= 57 || byte == 45 || byte == 95
}

pub open spec fn connection_text_rule(bytes: Seq<u8>, valid: bool) -> bool {
    &&& (valid ==> 1 <= bytes.len() <= 128)
    &&& (valid ==> forall |i: int| 0 <= i < bytes.len() ==> connection_byte(#[trigger] bytes[i]))
    &&& ((1 <= bytes.len() <= 128
        && forall |i: int| 0 <= i < bytes.len() ==> connection_byte(#[trigger] bytes[i])) ==> valid)
}

pub open spec fn connection_scope_rule(service: &str, id: Seq<u8>, services: Seq<&str>, valid: bool) -> bool {
    let member = exists |i: int| 0 <= i < services.len() && #[trigger] services[i]@ == service@;
    &&& (valid ==> member)
    &&& (valid ==> connection_text_rule(id, true))
    &&& (member && connection_text_rule(id, true) ==> valid)
}

}
