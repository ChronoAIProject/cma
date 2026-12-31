verus! {

pub open spec fn remote_authentication_rule(metadata: Option<bool>, selected: bool) -> bool {
    selected <==> (metadata is Some && metadata->Some_0)
}

pub open spec fn remote_origin_fields_rule(
    length: usize, fields: RemoteOriginFields<'_>, accepted: bool,
) -> bool {
    accepted == (length <= 2_048
        && (fields.scheme@, fields.path@) == ("https"@, "/"@)
        && fields.host is Some && fields.username@.len() == 0
        && fields.password is None && fields.query is None && fields.fragment is None)
}

pub open spec fn remote_canonical_origin_rule(entered: &str, canonical: &str, accepted: bool) -> bool {
    accepted == (entered@ == canonical@)
}

pub open spec fn remote_credential_control(path: Seq<u8>, i: int, byte: u8) -> bool {
    byte < 32 || byte == 127
        || (byte == 194 && i + 1 < path.len() && 128 <= path[i + 1] < 160)
}

pub open spec fn remote_credential_text_rule(path: Seq<u8>, accepted: bool) -> bool {
    accepted == (path.len() <= 4_096
        && forall |i: int| 0 <= i < path.len() ==>
            !remote_credential_control(path, i, #[trigger] path[i]))
}

}
