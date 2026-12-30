verus! {

pub open spec fn connection_byte(byte: u8) -> bool {
    65 <= byte <= 90 || 97 <= byte <= 122 || 48 <= byte <= 57 || byte == 45 || byte == 95
}

pub open spec fn allowed_name(name: Seq<u8>) -> bool {
    1 <= name.len() <= 128
        && forall |i: int| 0 <= i < name.len() ==> connection_byte(#[trigger] name[i])
}

pub open spec fn connection_scope_rule(name: Seq<u8>, selection: Option<(&str, &[&str])>, valid: bool) -> bool {
    let member = match selection {
        None => true,
        Some((service, services)) => exists |i: int| 0 <= i < services@.len()
            && #[trigger] services@[i]@ == service@,
    };
    &&& (valid ==> member)
    &&& (valid ==> allowed_name(name))
    &&& (member && allowed_name(name) ==> valid)
}

}
