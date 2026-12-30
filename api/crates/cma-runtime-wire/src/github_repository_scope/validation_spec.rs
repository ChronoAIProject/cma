use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn management_url_fields_rule(url: ManagementUrl<'_>, connection: &str) -> bool {
    &&& url.scheme@ == "https"@
    &&& url.host.is_some()
    &&& url.username@ == ""@
    &&& url.password.is_none()
    &&& url.path@ == "/keys/"@ + connection@
    &&& url.query.is_none()
    &&& url.fragment.is_none()
}

pub open spec fn repository_component_byte(byte: u8) -> bool {
    b'0' <= byte <= b'9' || b'A' <= byte <= b'Z' || b'a' <= byte <= b'z'
        || byte == b'.' || byte == b'_' || byte == b'-'
}

pub open spec fn repository_component_rule(bytes: Seq<u8>) -> bool {
    &&& 0 < bytes.len() <= 100
    &&& bytes != seq![b'.']
    &&& bytes != seq![b'.', b'.']
    &&& forall |i: int| 0 <= i < bytes.len() ==> repository_component_byte(#[trigger] bytes[i])
}

pub open spec fn repository_slug_rule(bytes: Seq<u8>) -> bool {
    exists |i: int| 0 <= i < bytes.len() && #[trigger] bytes[i] == b'/'
        && repository_component_rule(bytes.take(i))
        && repository_component_rule(bytes.skip(i + 1))
}

}
